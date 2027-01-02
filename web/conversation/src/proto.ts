export type About = "edit" | "message" | "place" | "stop";

export type Absent = { name: string, why: Why, since_ms: number | null };

export type AgentActivity = { kind: StepKind, subject: string };

export type AgentStatus = "running" | "failed" | "done" | "waiting";

export type Answering = { question: Id, text: string, waits: string | null };

export type AppReply = { "result": unknown } | { "error": string };

export type Archived = "by_hand" | "merged" | "closed" | "empty" | "unused" | "with_parent" | "by_thread" | "unknown";

export type ArtifactMessageOrigin = { artifact: Id, name: string };

export type At = string;

export type AutomationFindingRow = {
  id: Id;
  automationId: Id;
  automationName: string;
  threadId: Id | null;
  isError: boolean;
  statusLabel: string;
  summary: string;
  atMs: number;
  isPaused: boolean;
  canDismiss: boolean;
  canManage: boolean;
};

export type Awaited =
  | { "what": "threads", threads: Array<Id> }
  | { "what": "checks", pr?: string }
  | { "what": "review", pr?: string }
  | { "what": "build", of: Watched }
  | { "what": "time" }
  | { "what": "event", connector: string, event: string, subscription: Id }
  | { "what": "unknown" };

export type AwaitedSignInKind = "sign_in" | "key";

export type AwaitedSignInRow = {
  id: string;
  name: string;
  title: string;
  says: string;
  kind: AwaitedSignInKind;
  button: string;
  inProgress: string | null;
  canAct: boolean;
  elsewhere: string | null;
};

export type BackgroundTask = { id: string, subject: string, since_ms?: number, is_left?: boolean, helper?: string };

export type BesideBlock = { path: string, at: BlockRef };

export type Block =
  | { "type": "text", text: string }
  | { "type": "image", mime: string, data: Data, name?: string, size?: Size, thumbhash?: string, mark?: string }
  | { "type": "audio", mime: string, data: Data, size?: Size, thumbhash?: string, mark?: string }
  | { "type": "resource_link", uri: string, name: string, mime?: string, bytes?: number, resource?: ResourceOrigin }
  | { "type": "resource", uri: string, mime: string, data: Data, card?: Card, size?: Size, thumbhash?: string, mark?: string }
  | { "type": "structured", value: unknown }
  | { "type": "app", server: string, leads?: string, uri: string, html: Data, domains: Array<string>, hosts?: Hosts, input: unknown, result: unknown, given?: Data, card?: Card };

export type BlockRef = { seq: number, index: number };

export type Blocked = { category?: string, model?: string, went_on_with?: string };

export type Brief = { exit_code?: number, tests?: Tests, is_gone?: boolean, is_cut?: boolean };

export type Call =
  | { "call": "answer", question: Id, text: string, typed?: string }
  | { "call": "dismissQuestion", question: Id }
  | { "call": "reviewPermission", permission: Id }
  | { "call": "declinePermission", permission: Id }
  | { "call": "connectAwaited", owner: string }
  | { "call": "cancelAwaited", owner: string }
  | { "call": "openAutomationRun", runThread: Id }
  | { "call": "discussAutomationFinding", run: Id }
  | { "call": "dismissAutomationFinding", run: Id }
  | { "call": "pauseAutomation", automation: Id }
  | { "call": "editAutomation", automation: Id }
  | { "call": "giveSecret", request: Id, value: string | null }
  | { "call": "openPanel", name: Opens, detail: string, inTab?: boolean }
  | { "call": "openSubthreadThing", subthread: Id, at: BlockRef, title: string, kind: ThingKind, inTab?: boolean }
  | { "call": "openGallery", items: Array<GalleryItem>, at: number, inTab?: boolean }
  | { "call": "openScreen", screen: ScreenRef, inTab?: boolean }
  | { "call": "openLink", url: string, outside?: boolean }
  | { "call": "dontResume" }
  | { "call": "resume" }
  | { "call": "signIn" }
  | { "call": "turnOn" }
  | { "call": "editMessage", message: Id, text: string }
  | { "call": "removeMessage", message: Id }
  | { "call": "beginEdit", message: Id }
  | { "call": "leaveEdit", message: Id }
  | { "call": "sendNow", message: Id }
  | { "call": "takeBack", message: Id }
  | { "call": "moveMessage", message: Id, before: Id | null }
  | { "call": "interrupt", messages: Array<Id>, keepsWhatRuns: boolean }
  | { "call": "cancelWait", wait: Id }
  | { "call": "editGoal", goal: Id, text: string }
  | { "call": "resumeGoal", goal: Id }
  | { "call": "clearGoal", goal: Id }
  | { "call": "suggestion", suggestion: Id, act: SuggestionAct }
  | { "call": "changeLimit" }
  | { "call": "stopTask", task: string }
  | { "call": "broke", kind: string, error: string, stack: string }
  | { "call": "askToFix", seq: number }
  | { "call": "copy", text: string }
  | { "call": "replyTo", replyTo: ReplyTo, snapshot?: string }
  | { "call": "galleryAt", at: number }
  | { "call": "copyBlock", block: BlockRef }
  | { "call": "saveBlock", block: BlockRef }
  | { "call": "copyFile", path: string }
  | { "call": "saveFile", path: string }
  | { "call": "bringMedia", file: string, bytes: number, again: boolean }
  | { "call": "leaveMedia", file: string }
  | { "call": "mediaDrawn", what: MediaIs, ms: number, wasHere: boolean }
  | { "call": "needEvents", after: number }
  | { "call": "needOlder", before: number, until?: number }
  | { "call": "needStep", seq: number }
  | { "call": "needTurn", seq: number }
  | { "call": "needMatches", words: string, after: number }
  | { "call": "finding", finding: Finding }
  | { "call": "searchThreads", words: string }
  | { "call": "drawn", script: number }
  | { "call": "place", place: Place | null }
  | { "call": "key", key: string, ctrl: boolean, meta: boolean, alt: boolean, shift: boolean }
  | { "call": "released", key: string }
  | { "call": "closable", on: boolean }
  | { "call": "queues", on: boolean }
  | { "call": "strip", height: number }
  | { "call": "system", lessMotion: boolean }
  | { "call": "pressed" }
  | { "call": "entered" }
  | { "call": "refresh" }
  | { "call": "frame", id: number, of: FrameOf }
  | { "call": "leaveFrame", id: number }
  | { "call": "app", id: number, block: BlockRef, method: "tools/call" | "resources/read" | "ui/message" | "ui/update-model-context", params: unknown };

export type Card = { name: string, preview?: File, drawn?: Drawn, original?: File };

export type CheckedOut = { at: number, commit: string, branch?: string, repository?: string };

export type Checks = "none" | "pending" | "passing" | "failing";

export type Comes =
  | { "is": "coming", part: number, words: string }
  | { "is": "stalled", part: number, words: string }
  | { "is": "here" }
  | { "is": "cleared" }
  | { "is": "failed" };

export type ContextUsed = { tokens: number, window?: number, model?: string };

export type ConversationView = "transcript" | "summary";

export type CutOff = "meh" | "agent" | "unknown";

export type Data = { "text": string } | { "base64": string } | { "blob": { id: Id, bytes: number, text?: boolean } };

export type Delivered = { at: At, title: string, kind: ThingKind };

export type Drawn = { uri: string, mime: string, data: Data, size?: Size, thumbhash?: string, mark?: string };

export type Ended = "done" | "taken" | "refused";

export type Event = { seq: number, at_ms: number } & EventKind;

export type EventKind =
  | { "kind": "created", title: string, profile: Id, choice: ModelChoice, parent?: Id, is_sandboxed?: boolean }
  | { "kind": "renamed", title: string }
  | { "kind": "user_message", id: Id, content: Array<Block>, device: Id | null, queued?: boolean, from?: Sender, artifact?: ArtifactMessageOrigin, reply_to?: ReplyTo }
  | { "kind": "delivered", messages: Array<Id>, answers?: Array<Id> }
  | { "kind": "message_edited", id: Id, content: Array<Block> }
  | { "kind": "message_removed", id: Id }
  | { "kind": "message_held", id: Id, held: boolean }
  | { "kind": "message_moved", id: Id, before?: Id }
  | { "kind": "turn_started" }
  | { "kind": "agent_message", id: Id, content: Array<Block> }
  | { "kind": "replied", id: Id, content: Array<Block> }
  | { "kind": "plan", items: Array<PlanItem> }
  | { "kind": "compacted" }
  | { "kind": "waiting" } & Wait
  | { "kind": "wait_over", id: Id, end: WaitEnd, note: string, taken?: unknown }
  | { "kind": "step" } & Step
  | { "kind": "responded" } & Response
  | { "kind": "context_used" } & ContextUsed
  | { "kind": "checked_out" } & CheckedOut
  | { "kind": "blocked" } & Blocked
  | { "kind": "background", tasks: Array<BackgroundTask> }
  | { "kind": "wake_ups", wake_ups: Array<WakeUp> }
  | { "kind": "shown", content: Array<Block>, by: string, title?: string }
  | { "kind": "screen_used", by: string, id: string, title: string, about?: string, content: Array<Block> }
  | { "kind": "note", text: string, waits_for_you?: boolean, permission?: NotePermission }
  | { "kind": "asked", id: Id, question: string, choices: Array<string>, pick: number | null, blocks?: boolean, offer?: Offer }
  | { "kind": "answered", id: Id, answer: string, device: Id, queued?: boolean, from?: Sender }
  | { "kind": "question_withdrawn", id: Id, question: string, dismissed?: boolean }
  | { "kind": "secret_asked" } & SecretRequest
  | { "kind": "secret_given", id: Id, name: string, device: Id, path: string, until_ms: number }
  | { "kind": "secret_declined", id: Id, name: string, device: Id }
  | { "kind": "secret_withdrawn", id: Id, name: string }
  | { "kind": "suggested" } & Suggestion
  | { "kind": "suggestion_over", id: Id } & ({ "end": "started", thread: Id, subthread?: boolean } | { "end": "here" } | { "end": "dismissed" } | { "end": "withdrawn" } | { "end": "unknown" })
  | { "kind": "thread_split_off", thread: Id, title: string, project?: OtherProject, subthread?: boolean }
  | { "kind": "subthread_started", thread: Id, title: string, files?: Array<Block> }
  | { "kind": "subthread_adopted", thread: Id, title: string }
  | { "kind": "parent_changed", parent?: Sender }
  | { "kind": "subthread_finished", thread: Id, title: string, summary: string, end: SubthreadEnd, waits_for_you?: boolean, shown?: Delivered }
  | { "kind": "thread_told", thread: Id, title: string, message: string, files?: Array<Block> }
  | { "kind": "thread_read", thread: Id, title: string }
  | { "kind": "thread_stopped", thread: Id, title: string }
  | { "kind": "model_changed", choice: ModelChoice }
  | { "kind": "handed_off", from: Id, from_choice: ModelChoice, account: Id, choice: ModelChoice }
  | { "kind": "paused", window: string, until_ms: number, auto_resume: boolean, tries_again: boolean, cut_off?: CutOff }
  | { "kind": "resumed" }
  | { "kind": "sign_in_needed", text: string, told: boolean }
  | { "kind": "turn_finished", usage: Usage, nothing_for_you?: boolean, goes_on?: boolean } & ({ "outcome": "finished" } | { "outcome": "interrupted" } | { "outcome": "failed", error: string })
  | { "kind": "goal_set", id: Id, text: string }
  | { "kind": "goal_edited", id: Id, text: string }
  | { "kind": "goal_resumed", id: Id }
  | { "kind": "goal_stuck", id: Id, why: StuckBy, note?: string }
  | { "kind": "goal_over", id: Id, end: GoalEnd, note?: string }
  | { "kind": "pr_changed", pr: PullRequest, note: string }
  | { "kind": "pinned", pinned: boolean }
  | { "kind": "unread", unread: boolean, because?: string }
  | { "kind": "archived", why: Archived, by?: Sender }
  | { "kind": "trying", folder?: string, agreed?: string }
  | { "kind": "noted", by: string, note?: unknown }
  | { "kind": "restored" }
  | { "kind": "expired" }
  | { "kind": "memory_changed", content_hash: string }
  | { "kind": "skipped" } & Skipped
  | { "kind": "unknown" };

export type Fact = { "is": "words", spare: string, words: string } | { "is": "lines", added: number, removed: number };

export type File = { mime: string, data: Data, size?: Size, thumbhash?: string, mark?: string };

export type FileChange = { path: string, added: number, removed: number };

export type Finding = { words: string, says: string, can_step: boolean, note: string | null };

export type FrameCommand =
  | { "type": "start", token: string, max_message_bytes?: number }
  | { "type": "set_theme", theme: Theme, background: string }
  | { "type": "load", document: number, url: string, title: string, swap: boolean, allow_forms?: boolean }
  | { "type": "post", document: number, message: string }
  | { "type": "set_covered", is_covered: boolean }
  | { "type": "focus" };

export type FrameEvent =
  | { "type": "loaded", document: number }
  | { "type": "message", document: number, message: string, user_activation: boolean }
  | { "type": "navigated_away", document: number }
  | { "type": "cover_pressed" };

export type FrameOf = { "is": "card", at: BlockRef } | { "is": "model" } | { "is": "mermaid" };

export type GalleryEntry = { at: BlockRef, block: Block, path?: string };

export type GalleryItem =
  | { "is": "block", seq: number, index: number }
  | { "is": "file", path: string, mime?: string, bytes?: number };

export type Goal = {
  id: Id;
  text: string;
  since_ms: number;
  turns: number;
  note: string | null;
  needs_you: boolean;
  can_resume: boolean;
};

export type GoalEnd = "met" | "dropped" | "cleared" | "unknown";

export type Held =
  | { "by": "away", device: string }
  | { "by": "limit", device: string, most: number, ahead: number }
  | { "by": "agent_off", words: string, undone_with: string | null };

export type Host = { platform: Platform, runsPages: boolean };

export type Hosts = { asks: Array<string>, loads: Array<string> };

export type Id = string;

export type Live =
  | { "live": "text", message: Id, append: string }
  | { "live": "trouble", text: string }
  | { "live": "thinking", summary?: string }
  | { "live": "background", task: string, command: string, output: string, last_output_ms: number | null }
  | { "live": "workflow", task: string, workflow: Workflow }
  | { "live": "unknown" };

export type Look = { isDark: boolean, colours: Record<string, string> };

export type Made = {
  names: Array<string>;
  title: string;
  icon: string;
  tone: Tone;
  says: string;
  more: string | null;
  facts: Array<Fact>;
  link: string;
};

export type Matches = { seq: number, count: number };

export type MediaIs = "preview" | "original" | "light";

export type ModelChoice = { model: string, effort?: string };

export type Names = {
  devices: { [key in Id]: string };
  profiles: { [key in Id]: ProfileName };
  models: { [key in Id]: { [key in string]: string } };
  artifacts?: { [key in Id]: string };
  threads?: { [key in Id]: string };
};

export type NotePermission = { id: Id, end?: PermissionEnd };

export type Offer = { title: string, prompt: string, project?: OtherProject, subthread?: boolean };

export type OpenTarget =
  | { "kind": "at", at: unknown, replace?: boolean }
  | { "kind": "thread", thread: string }
  | { "kind": "link", link: string }
  | { "kind": "prompt", text: string, source?: string, user_activation?: boolean };

export type Opens = "changes" | "thread" | "file" | "page" | "attachment" | "resource" | "artifact";

export type OtherProject = { id: Id, name: string };

export type OutOfReach = { says: string, since_ms: number };

export type PageEvent =
  | { "type": "render", at?: unknown, data: unknown, threads?: unknown }
  | { "type": "theme_changed", theme: Theme, style: { [key in string]: string } }
  | { "type": "resolved", id: number, result?: unknown }
  | { "type": "rejected", id: number, reason: string };

export type PageRequest =
  | { "type": "open", id: number, target: OpenTarget }
  | { "type": "run_action", id: number, name: string, about?: unknown, confirm?: string, user_activation?: boolean }
  | { "type": "thread_details", id: number, thread: string }
  | { "type": "copy", id: number, text: string }
  | { "type": "refresh", id: number }
  | { "type": "set_state", value?: unknown }
  | { "type": "key_down", key: string, ctrl: boolean, meta: boolean, alt: boolean, shift: boolean }
  | { "type": "key_up", key: string }
  | { "type": "pointer_down" };

export type PermissionEnd = "done" | "declined" | "over" | "unknown";

export type PermissionRow = {
  id: Id;
  stage: PermissionStage;
  title: string;
  says: string;
  trouble: string | null;
  whereToAnswer: string | null;
  canReview: boolean;
  canDecline: boolean;
  targetArtifact: Id | null;
};

export type PermissionStage = "waiting" | "approved" | "done" | "declined" | "over" | "unknown";

export type Place = { key: string, offset: number };

export type PlanItem = { text: string, status: PlanStatus };

export type PlanStatus = "pending" | "doing" | "done";

export type Platform = "desktop" | "mobile";

export type PrState = "draft" | "open" | "merged" | "closed";

export type PrStatus =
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

export type Printed = {
  line: string | null;
  last_ms: number | null;
  silent_from_ms: number | null;
  command: string | null;
  output: string;
};

export type ProfileName = { agent: string, name: string, has_key: boolean };

export type ProjectIcon =
  | { "kind": "monogram", label: string, tint: number, image?: ProjectIconImage, glyph?: string }
  | { "kind": "chat" };

export type ProjectIconImage = { sum: string, fades_on_dark: boolean, fades_on_light: boolean };

export type PullRequest = {
  node?: string;
  number: number;
  url: string;
  title?: string;
  state: PrState;
  checks: Checks;
  changes_requested: boolean;
  status: PrStatus;
};

export type PullRequestDrawn = {
  number: number;
  title: string;
  is_open: boolean;
  url: string;
  icon: string;
  tone: Tone;
  status: string;
  says: string;
};

export type PullRequestsDrawn = {
  icon: string;
  tone: Tone;
  words: string;
  says: string;
  each: Array<PullRequestDrawn>;
  is_many: boolean;
};

export type ReplyPart =
  | { "is": "selection", section?: string, from?: number, to?: number }
  | { "is": "prose", section?: string, line?: number }
  | { "is": "lines", from: number, to: number }
  | { "is": "element", label: string, tag?: string }
  | { "is": "spot", x: number, y: number }
  | { "is": "area", x: number, y: number, width: number, height: number }
  | { "is": "mesh", name?: string, node?: number, point?: [number, number, number] }
  | { "is": "unknown" };

export type ReplyTarget =
  | { "is": "message", id: Id, seq: number }
  | { "is": "block", at: At, name?: string }
  | { "is": "file", path: string, name?: string }
  | { "is": "artifact", id: Id, name?: string }
  | { "is": "unknown" };

export type ReplyTo = {
  to: ReplyTarget;
  part?: ReplyPart;
  excerpt?: string;
  is_open_only?: boolean;
  has_snapshot?: boolean;
};

export type ResourceOrigin = { server: string, leads?: string, uri: string };

export type Response = {
  began_ms: number;
  ended_ms: number;
  first_chunk_ms?: number;
  model?: string;
  usage?: Usage;
  helper?: string;
  cut_off?: boolean;
};

export type ScreenRef = { by: string, id: string };

export type SecretRequest = { id: Id, name: string, why: string, minutes: number };

export type Sender = { thread: Id, title: string };

export type Sending = {
  content: Array<Block>;
  id: Id;
  at_ms: number;
  queued: boolean;
  starts: boolean;
  goes_back: boolean;
  busy: boolean;
  waits_for: string | null;
  handed_to: string | null;
  is_only_here: boolean;
  not_sent: string | null;
  held: boolean;
  from: Sender | null;
  artifact?: ArtifactMessageOrigin;
  reply_to?: ReplyTo;
};

export type Size = { width: number, height: number };

export type Skipped = { last: number, steps: number, failed: number, files?: Array<FileChange> };

export type Step = {
  id: string;
  action: StepKind;
  subject: string;
  status: StepStatus;
  files?: Array<FileChange>;
  result?: Array<Block>;
  helper?: string;
  tool?: string;
  brief?: Brief;
  about?: string;
  mcp?: StepMcp;
};

export type StepKind = "read" | "edit" | "run" | "search" | "other";

export type StepMcp = { source: StepMcpSource, tool: string, input?: unknown };

export type StepMcpSource =
  | { "kind": "service", extension: string, installation?: string }
  | { "kind": "extension", extension: string, mark?: string }
  | { "kind": "server", name: string }
  | { "kind": "unknown" };

export type StepStatus = "running" | "done" | "failed";

export type StuckBy = "blocked" | "no_progress" | "turn_limit" | "failed" | "paused" | "unknown";

export type SubthreadDevice = { name: string, icon: string };

export type SubthreadEnd = "finished" | "stopped" | "failed";

export type SubthreadNow = {
  title: string;
  began_ms: number;
  state: SubthreadState;
  is_working: boolean;
  is_away: boolean;
  asks: string | null;
  device: SubthreadDevice | null;
  profile: SubthreadProfile | null;
  project: SubthreadProject | null;
  pr: PullRequestsDrawn | null;
};

export type SubthreadProfile = { name: string, icon: string };

export type SubthreadProject = { name: string, icon: ProjectIcon };

export type SubthreadState = "needs_you" | "failed" | "unread" | "working" | "later" | "quiet";

export type Suggestion = { id: Id, title: string, why: string, prompt: string, project?: OtherProject, subthread?: boolean };

export type SuggestionAct = "start" | "here" | "dismiss";

export type Summary = {
  seq: number;
  title: string;
  profile: Id;
  pr: PullRequest | null;
  away_since_ms: number | null;
  cut_off: OutOfReach | null;
  is_about_to_start: boolean;
  asks_nothing: boolean;
  has_expired: boolean;
  in_space: boolean;
  goal: Goal | null;
  background: Array<BackgroundTask>;
  waiting: Array<WaitingItem>;
};

export type Tell =
  | { "tell": "start", token: string, host: Host, look: Look, pace: number, names: Names }
  | { "tell": "load", thread: Id, summary: Summary, events: Array<Event>, place: Place | null, sending: Array<Sending>, picturesHere: Array<string>, widgets?: Record<string, Widget>, view?: ConversationView }
  | { "tell": "viewMode", view: ConversationView }
  | { "tell": "only", thread: Id, hasExpired: boolean, at: BlockRef, block: Block, path?: string, beside?: Array<BesideBlock> }
  | { "tell": "gallery", thread: Id, hasExpired: boolean, pictures: Array<GalleryEntry>, at: number }
  | { "tell": "viewPictures", pictures: Array<GalleryEntry>, at: number }
  | { "tell": "showAt", at: number }
  | { "tell": "append", event: Event, summary: Summary }
  | { "tell": "older", events: Array<Event>, widgets?: Record<string, Widget>, complete?: boolean, range?: [number, number] }
  | { "tell": "widgets", widgets?: Record<string, Widget>, complete?: boolean, range?: [number, number] }
  | { "tell": "turn", seq: number, events: Array<Event> | null }
  | { "tell": "step", seq: number, step: Step | null, widget?: Widget }
  | { "tell": "live", live: Live }
  | { "tell": "printed", task: string, printed: Printed }
  | { "tell": "workflow", task: string, progress: WorkflowProgress }
  | { "tell": "summary", summary: Summary }
  | { "tell": "sending", messages: Array<Sending> }
  | { "tell": "made", thread: Id, made: Array<Made> }
  | { "tell": "screens", thread: Id, open: Array<ScreenRef> }
  | { "tell": "subthreads", thread: Id, now: { [key in Id]: SubthreadNow } }
  | { "tell": "absent", thread: Id, absent: Absent | null }
  | { "tell": "held", thread: Id, held: Held | null }
  | { "tell": "permissions", thread: Id, rows: Array<PermissionRow> }
  | { "tell": "awaitedSignIns", thread: Id, rows: Array<AwaitedSignInRow> }
  | { "tell": "automationFindings", thread: Id, rows: Array<AutomationFindingRow> }
  | { "tell": "look", look: Look }
  | { "tell": "names", names: Names }
  | { "tell": "computer", name: string | null, isOffline: boolean, localHost: string | null, opensPorts: boolean }
  | { "tell": "inset", bottom: number, joined: boolean }
  | { "tell": "strip", on: boolean }
  | { "tell": "refreshed" }
  | { "tell": "choose", number: number | null }
  | { "tell": "answering", answer: Answering | null }
  | { "tell": "reply", text: string }
  | { "tell": "find", seq: number, words: Array<string> }
  | { "tell": "openFind" }
  | { "tell": "findWords", words: string | null }
  | { "tell": "findStep", older: boolean }
  | { "tell": "matches", words: string, after: number, matches: Array<Matches>, through: number, isCut: boolean, note: string | null }
  | { "tell": "settled", about: About, message: Id | null, ended: Ended }
  | { "tell": "media", file: string, comes: Comes }
  | { "tell": "latest" }
  | { "tell": "copyMessage" }
  | { "tell": "replyToMessage" }
  | { "tell": "dismiss" }
  | { "tell": "secretTold", request: Id, error: string | null }
  | { "tell": "frame", id: number, address: string | null }
  | { "tell": "appReply", id: number, reply: AppReply };

export type Tests = { passed: number, failed: number };

export type Theme = "dark" | "light";

export type ThingKind = "page" | "drawing" | "table" | "chart" | "text" | "picture" | "file";

export type Tone = "quiet" | "open" | "failed" | "queued" | "merged";

export type Usage = { input: number, output: number, cache_read: number, cache_write: number, cost_micros?: number };

export type Wait = {
  id: Id;
  for: Awaited;
  text: string;
  until_ms: number;
  has_deadline?: boolean;
  is_automatic?: boolean;
};

export type WaitEnd = "happened" | "too_late" | "cancelled";

export type WaitLink = { label: string, target: WaitTarget };

export type WaitTarget = { "is": "thread", thread: Id } | { "is": "url", url: string };

export type WaitingItem = {
  ids: Array<Id>;
  kind: WaitingKind;
  label: string;
  text: string;
  target?: WaitTarget;
  links?: Array<WaitLink>;
  at_ms?: number;
  show_time: boolean;
  is_timer: boolean;
};

export type WaitingKind = "pr" | "build" | "timer" | "thread" | "event";

export type WakeUp = { id: string, text?: string, at_ms?: number };

export type Watched =
  | { "is": "commit", repository: string, commit: string }
  | { "is": "run", repository: string, run: number }
  | { "is": "pull_request", repository: string, number: number };

export type Why = "cant_reach_gateway" | "offline" | "updating" | "suspended";

export type Widget = { title?: string, link?: WidgetLink, blocks: Array<WidgetBlock> };

export type WidgetBlock =
  | { "block": "heading", text: string }
  | { "block": "text", text: string }
  | { "block": "quiet", text: string }
  | { "block": "stats", stats: Array<WidgetStat> }
  | { "block": "facts", rows: Array<[string, string]>, code?: Array<string> }
  | { "block": "rows", rows: Array<WidgetRow> }
  | { "block": "unknown" };

export type WidgetLink = { label: string, url: string };

export type WidgetRow = {
  title: string;
  tone?: WidgetTone;
  mono: boolean;
  detail: string;
  body?: string;
  indent: number;
  says: string;
  url?: string;
};

export type WidgetStat = { label: string, value: string, detail?: string, tone?: WidgetTone };

export type WidgetTone = "good" | "warn" | "bad" | "unknown";

export type Workflow = { steps: Array<WorkflowStep> };

export type WorkflowAgent = {
  id: string;
  name: string;
  status: AgentStatus;
  began_ms?: number;
  ended_ms?: number;
  model?: string;
  prompt?: string;
  activity?: AgentActivity;
};

export type WorkflowProgress = { step: string | null, count: string | null, running: string, steps: Array<WorkflowStep> };

export type WorkflowStep = {
  name: string;
  total: number;
  done: number;
  running: number;
  failed: number;
  is_over?: boolean;
  began_ms?: number;
  ended_ms?: number;
  agents: Array<WorkflowAgent>;
};
