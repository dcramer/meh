import type { AgentActivity, AutomationFindingRow, AwaitedSignInRow, Data, Block, Card, Event, EventKind, Held, Made, Names, PermissionRow, ScreenRef, SubthreadNow, Summary, Usage, WaitingItem, Widget, WorkflowAgent, WorkflowProgress, WorkflowStep } from "../src/proto.ts";
import { boardPage, boardStill, layers } from "./board.ts";
import { pawn } from "./model.ts";
import { HOSTILE_APP, HOSTILE_MARKDOWN } from "./hostile.ts";

export interface Scene {
  thread: string;
  summary: Summary;
  events: Event[];
  live?: { message: string; text: string };
  made?: Made[];
  open?: ScreenRef[];
  subthreads?: Record<string, SubthreadNow>;
  held?: Held;
  permissions?: PermissionRow[];
  awaitedSignIns?: AwaitedSignInRow[];
  automationFindings?: AutomationFindingRow[];
  widgets?: Record<string, Widget>;
  workflow?: { task: string; progress: WorkflowProgress };
  then?: EventKind[];
}

const waitingPermission: PermissionRow = {
  id: "p1", stage: "waiting", title: "Add Postgres from acme/tools?", says: "Claude needs your permission", trouble: null, whereToAnswer: null, canReview: true, canDecline: true, targetArtifact: null,
};
const permissionLines = (): Line[] => [
  [9, { kind: "user_message", id: "m1", device: DESK, content: text("Can you install the postgres extension from acme/tools?") }],
  [9, { kind: "turn_started" }],
  [8, { kind: "agent_message", id: "m2", content: text("Found it. It needs your okay.") }],
  [8, { kind: "note", text: "Claude needs your permission to add Postgres from acme/tools.", permission: { id: "p1" } }],
];
const permission = (change: Partial<PermissionRow>, now: number, ...more: Line[]) => ({
  ...scene("Fix the slow query", [...permissionLines(), ...more], now),
  permissions: [{ ...waitingPermission, ...change }],
});
const withoutEvents = (its: Scene): Scene => ({ ...its, events: [], summary: { ...its.summary, seq: 0 } });

export const usage: Usage = { input: 1200, output: 800, cache_read: 40_000, cache_write: 900 };
const choice = { model: "claude-opus-5-5", effort: "high" };
const PROFILE = "01JPROFILE0000000000000001";
const PHONE = "01JDEVICE00000000000000001";
const DESK = "01JDEVICE00000000000000002";
const MINUTE = 60_000;
const DAY = 24 * 60;
const LONG_COMMAND = `python3 - <<'PY'\n${"print(json.dumps({'rows': 12}))\n".repeat(30)}`.slice(0, 1000);

export const names: Names = {
  devices: { [PHONE]: "your phone", [DESK]: "this computer" },
  profiles: { [PROFILE]: { agent: "Claude", name: "Work Claude", has_key: false } },
  models: { [PROFILE]: { "claude-opus-5-5": "Opus", "claude-sonnet-5-5": "Sonnet" } },
};

const SPEC_MD = `# Each connector is its own MCP server in the agent, already signed in: a spec

> **Proposed.** Nothing is built. It changes one decision of #266, "One server in the agent, called \`connectors\`". The rest of #266 stays: the gateway keeps the keys and calls the services.

## Why

An agent gets all connectors as one MCP server, \`meh_connectors\`, which \`mehd\` merges from every connector that is on. Tool names carry a prefix, and the agent can't tell where one service ends and the next one starts.

- A server's own instructions are lost in the merged text
- One slow service holds up the tools of all the others
- Turning one off changes the whole list

## How

Each connector is a server of its own, and \`mehd\` signs it in.
`;
const CHART = `<svg xmlns="http://www.w3.org/2000/svg" width="640" height="260" viewBox="0 0 640 260"><rect width="640" height="260" fill="#fff"/><g fill="none" stroke="#dcdad5"><path d="M50 40h560M50 100h560M50 160h560"/></g><path d="M50 60 130 72 210 58 290 80 370 190 450 198 530 201 610 200" fill="none" stroke="#1b7a99" stroke-width="3"/><g font-family="sans-serif" font-size="13" fill="#5e5c57"><text x="50" y="24">Token refreshes per second</text><text x="50" y="240">before</text><text x="560" y="240">after</text></g></svg>`;

const FOLDED = `It works. The second build keeps up with live speech, and **Ctrl** isn't taken by anything else.

| Build | Result |
| --- | --- |
| First | Too slow<br>9.5 s for 11 s of audio |
| Second | <b>Keeps up</b>, with \`cat log | tail\` running |

<details><summary>Second build: full output</summary>

\`\`\`
ready {"runs_on":"CPU"} 0.52s
   1.25s  Can you
   1.75s  Can you check why the test
   2.36s  Can you check why the test timeout
\`\`\`

It ended with exit code 0, and nothing was blocked.

<details>
<summary>What <code>parakeet</code> logged</summary>

- sched buffer CPU &rarr; 24.2 MB
- sched buffer CPU &rarr; 56.4 MB

</details>
</details>

> [!WARNING]
> SmartScreen is still untested.

Press <kbd>Ctrl</kbd> <kbd>M</kbd> to try it. It needs 10<sup>6</sup> samples.<!-- measured twice -->`;

const screen = (n: number, width: number, height: number) => {
  const rows = Array.from({ length: 5 }, (_, i) => `<rect x="${width * 0.3}" y="${height * (0.2 + i * 0.14)}" width="${width * (i === n % 5 ? 0.62 : 0.5)}" height="${height * 0.08}" rx="6" fill="${i === n % 5 ? "#1b7a99" : "#dcdad5"}"/>`).join("");
  return `<svg xmlns="http://www.w3.org/2000/svg" width="${width}" height="${height}" viewBox="0 0 ${width} ${height}"><rect width="${width}" height="${height}" fill="#fff"/><rect width="${width * 0.24}" height="${height}" fill="#f0efec"/><text x="${width * 0.3}" y="${height * 0.13}" font-family="sans-serif" font-weight="700" font-size="${height * 0.06}" fill="#1b1c1e">Settings ${n + 1}</text>${rows}</svg>`;
};
const SCREENS: [width: number, height: number][] = [[1280, 800], [1280, 800], [390, 844], [1280, 800], [820, 1180], [1280, 800], [390, 844], [1280, 800]];

const GIVEN = {
  input: { burst: 32 },
  result: {
    content: [{ type: "text", text: "32 calls before, 1 after." }],
    structuredContent: { rows: [["Before", 32], ["After", 1]] },
  },
};

export const blobs: Record<string, { mime: string; body: string; isBase64?: boolean; preview?: string }> = {
  ...Object.fromEntries(SCREENS.flatMap(([width, height], i) => ["blob-screen", "plain"].map((kind) => [`${kind}-${i}`, { mime: "image/svg+xml", body: screen(i, width, height) }]))),
  "blob-chart": { mime: "image/svg+xml", body: CHART },
  "blob-log": { mime: "text/plain", body: Array.from({ length: 900 }, (_, i) => `[${i}] refresh account=${i % 32} waited=${i % 7}ms`).join("\n") },
  "blob-pawn": { mime: "model/gltf-binary", body: pawn(), isBase64: true, preview: "pawn.png" },
  "blob-pawn-jumping": { mime: "model/gltf-binary", body: pawn({ moves: true }), isBase64: true, preview: "pawn.png" },
  "blob-board": { mime: "image/svg+xml", body: boardStill },
  "blob-layers": { mime: "application/octet-stream", body: layers },
  "blob-given": { mime: "application/json", body: JSON.stringify(GIVEN) },
};

const BENCH_APP = `<!doctype html><meta charset="utf-8"><style>
:root{color-scheme:light dark}body{margin:0;font:13px system-ui;padding:14px 12px;color:light-dark(#1b1c1e,#f1efeb);background:light-dark(#fff,#191a1d)}
div.row{display:grid;grid-template-columns:56px 1fr 40px;gap:10px;align-items:center;margin-bottom:10px}i{display:block;height:8px;border-radius:2px;background:light-dark(#76777c,#8a8c92)}
button{font:inherit;padding:4px 10px;margin-right:6px}p:empty{display:none}</style><div id="rows"></div><button id="again">Run it again</button><button id="docs">Docs</button><button id="say">Ask about it</button><p id="out"></p>
<script>
let next=1;const waiting=new Map();
const send=(m)=>parent.postMessage({jsonrpc:"2.0",...m},"*");
const ask=(method,params)=>new Promise((r)=>{const id=next++;waiting.set(id,r);send({id,method,params})});
const size=()=>send({method:"ui/notifications/size-changed",params:{height:document.documentElement.getBoundingClientRect().height}});
const draw=(rows)=>{document.getElementById("rows").replaceChildren(...rows.map(([name,n])=>{const d=document.createElement("div");d.className="row";const a=document.createElement("span");a.textContent=name;const b=document.createElement("i");b.style.width=Math.max(3,n/32*92)+"%";const c=document.createElement("span");c.textContent=n;c.style.textAlign="right";d.append(a,b,c);return d}));size()};
addEventListener("message",(e)=>{const m=e.data;if(m.id!==undefined&&!m.method){waiting.get(m.id)?.(m);return}
 if(m.method==="ui/notifications/tool-result")draw(m.params.structuredContent.rows);
 if(m.method==="ui/notifications/host-context-changed")document.documentElement.style.colorScheme=m.params.theme;
 if(m.method==="ui/resource-teardown")send({id:m.id,result:{}})});
ask("ui/initialize",{appInfo:{name:"bench",version:"1"},appCapabilities:{},protocolVersion:"2026-01-26"}).then((r)=>{document.documentElement.style.colorScheme=r.result.hostContext.theme;send({method:"ui/notifications/initialized"})});
const out=(r)=>{document.getElementById("out").textContent=JSON.stringify(r.result??r.error);size()};
document.getElementById("again").onclick=()=>ask("tools/call",{name:"refresh_bench",arguments:{burst:32}}).then(out);
document.getElementById("docs").onclick=()=>ask("ui/open-link",{url:"https://example.com/bench"}).then(out);
document.getElementById("say").onclick=()=>ask("ui/message",{role:"user",content:[{type:"text",text:"Why was it 32 before?"}]}).then(out);
</script>`;

const app = (html: string, domains: string[] = []): Block => ({
  type: "app",
  server: "bench-tools",
  uri: "ui://bench-tools/refresh-calls.html",
  html: { text: html },
  domains,
  hosts: { asks: domains, loads: domains },
  ...GIVEN,
});

const chart = (title: string, value: unknown): Block => ({
  type: "resource", uri: `meh://shown/${title}`, mime: "application/vnd.meh.chart+json", data: { text: JSON.stringify(value) },
});
export const shot = (i: number): Extract<Block, { type: "image" }> => {
  const [width, height] = SCREENS[i]!;
  return { type: "image", mime: "image/svg+xml", data: { blob: { id: `blob-screen-${i}`, bytes: 90_000 } }, name: `settings-${i + 1}.png`, size: { width, height } };
};
const BLUR = "3OcRJYB4d3h/iIeHeEh3eIhw+j2w";
const gone = (i: number, where: "cleared" | "away" | "plain" = "cleared"): Block => ({ ...shot(i), data: { blob: { id: `${where}-${i}`, bytes: 18_400_000 } }, thumbhash: BLUR });
const cleared = (id: string, subject: string, more: Partial<Extract<EventKind, { kind: "step" }>> = {}): EventKind => ({ kind: "step", id, action: "run", subject, status: "done", result: text(""), brief: { is_gone: true }, ...more });
const file = (name: string, bytes: number): Block => ({ type: "resource_link", uri: `file:///home/mia/.meh/files/01JTHREADRELEASE/01JPARCEL/${encodeURIComponent(name)}`, name, bytes });
const text = (words: string): Block[] => [{ type: "text", text: words }];

export const idle: Summary = {
  seq: 0, title: "", profile: PROFILE, pr: null,
  away_since_ms: null, cut_off: null,
  is_about_to_start: false, in_space: false,
  asks_nothing: false,
  has_expired: false,
  goal: null,
  background: [], waiting: [],
};

function toWaitingItem(event: Extract<EventKind, { kind: "waiting" }>): WaitingItem {
  const cap = (s: string) => (!s || /[A-Z]/.test(s.split(/\s/, 1)[0] ?? "") ? s : s[0]!.toUpperCase() + s.slice(1));
  const what = event.for;
  if (what.what === "time") {
    return { ids: [event.id], kind: "timer", label: event.text || "Timer", text: event.text, at_ms: event.until_ms, show_time: true, is_timer: true };
  }
  if (what.what === "checks") {
    return { ids: [event.id], kind: "pr", label: cap(event.text), text: event.text, at_ms: event.until_ms, show_time: !!event.has_deadline, is_timer: false };
  }
  if (what.what === "review") {
    return { ids: [event.id], kind: "pr", label: cap(event.text.replace(/^a /, "")), text: event.text, at_ms: event.until_ms, show_time: !!event.has_deadline, is_timer: false };
  }
  if (what.what === "build") {
    return { ids: [event.id], kind: "build", label: cap(event.text), text: event.text, at_ms: event.until_ms, show_time: !!event.has_deadline, is_timer: false };
  }
  if (what.what === "threads") {
    const target = what.threads.length === 1 ? { is: "thread" as const, thread: what.threads[0]! } : undefined;
    return { ids: [event.id], kind: "thread", label: event.text.replace(/^"|"$/g, ""), text: event.text, ...(target && { target }), at_ms: event.until_ms, show_time: !!event.has_deadline, is_timer: false };
  }
  return { ids: [event.id], kind: "timer", label: cap(event.text), text: event.text, at_ms: event.until_ms, show_time: !!event.has_deadline, is_timer: false };
}

export function summaryAfter(before: Summary, event: Event): Summary {
  const now = { ...before, seq: event.seq };
  switch (event.kind) {
    case "user_message":
      return { ...now, is_about_to_start: true };
    case "turn_started":
    case "delivered":
      return { ...now, is_about_to_start: false };
    case "background": {
      const since = (id: string) => before.background.find((task) => task.id === id)?.since_ms ?? event.at_ms;
      return { ...now, background: event.tasks.map((task) => ({ since_ms: since(task.id), ...task })) };
    }
    case "goal_set":
      return { ...now, goal: { id: event.id, text: event.text, since_ms: event.at_ms, turns: 1, ...GOING } };
    case "goal_edited":
      return { ...now, goal: before.goal && { ...before.goal, text: event.text, ...GOING } };
    case "goal_resumed":
      return { ...now, goal: before.goal && { ...before.goal, ...GOING } };
    case "goal_stuck":
      return { ...now, goal: before.goal && { ...before.goal, note: event.note ?? "The agent is blocked.", needs_you: event.why !== "paused", can_resume: true } };
    case "goal_over":
      return { ...now, goal: null };
    case "waiting":
      return { ...now, waiting: [...before.waiting, toWaitingItem(event)] };
    case "wait_over":
      return { ...now, waiting: before.waiting.filter(({ ids }) => !ids.includes(event.id)) };
    case "wake_ups":
      return {
        ...now,
        waiting: [
          ...before.waiting.filter(({ ids }) => ids.length > 0),
          ...event.wake_ups.map((w): WaitingItem => ({
            ids: [],
            kind: "timer",
            label: w.text || "Scheduled",
            text: w.text ?? "",
            ...(w.at_ms !== undefined && { at_ms: w.at_ms }),
            show_time: w.at_ms !== undefined,
            is_timer: true,
          })),
        ],
      };
    case "expired":
      return { ...now, has_expired: true };
    default:
      return now;
  }
}

const GOING = { note: null, needs_you: false, can_resume: false };
const GOAL = "All checkout tests pass 20 times in a row, with nothing skipped";

type Line = [minutesAgo: number, kind: EventKind];

function scene(title: string, lines: Line[], now: number, more: Partial<Summary> = {}, live?: Scene["live"]): Scene {
  const first = lines[0]![0];
  const all: Line[] = [[first, { kind: "created", title, profile: PROFILE, choice }], ...lines];
  const events = all.map(([ago, kind], i): Event => ({ seq: i + 1, at_ms: now - ago * MINUTE, ...kind }));
  const summary: Summary = {
    ...events.reduce(summaryAfter, idle), title, ...more,
  };
  const thread = `01JTHREAD${title.replace(/[^A-Za-z]/g, "").toUpperCase().padEnd(17, "0").slice(0, 17)}`;
  return { thread, summary, events, subthreads: subthreadsIn(events), ...(live && { live }) };
}

function subthreadsIn(events: Event[]): Record<string, SubthreadNow> {
  const all: Record<string, SubthreadNow> = {};
  for (const event of events) {
    if (event.kind === "subthread_started") all[event.thread] = { title: event.title, began_ms: event.at_ms, state: "working", is_working: true, is_away: false, asks: null, device: null, profile: null, project: null, pr: null };
    const over = event.kind === "subthread_finished" && all[event.thread];
    if (over) Object.assign(over, { state: "quiet", is_working: false });
  }
  return all;
}

const BUILD_AND_SHOOT = "ls node_modules 2>/dev/null | head -5; [ -d node_modules ] || npm ci 2>&1 | tail -3; npm run build 2>&1 | tail -3; for s in opened steps running; do node test/browser/shots.ts $s; done";
const ran = (ago: number, tookMinutes: number, step: Omit<Extract<EventKind, { kind: "step" }>, "kind" | "status"> & { status?: "failed" }): Line[] => {
  const { result: _, files: __, brief: ___, ...begun } = step;
  return [[ago, { ...begun, kind: "step", status: "running" }], [ago - tookMinutes, { status: "done", ...step, kind: "step" }]];
};
const ANALYSIS = "01JTHREADANALYSIS000000000";
const YOUR_TURN: EventKind = { kind: "note", text: "Reached the limit for automatic turns. Send a message to continue.", waits_for_you: true };
const INSTALLS = { windows: "01JTHREADINSTALLWINDOWS000", linux: "01JTHREADINSTALLLINUX00000", macos: "01JTHREADINSTALLMACOS00000" };
const RELEASE = "01JTHREADRELEASE0000000000";

const tasked = ({ events, ...rest }: Scene): Scene => ({
  ...rest,
  events: events.map((event) => (event.kind === "created" ? { ...event, parent: RELEASE } : event)),
});

const handedOut: Line[] = [
  [12, { kind: "user_message", id: "m1", device: DESK, content: text("Check that 2.5 installs everywhere, and fix what doesn't.") }],
  [12, { kind: "turn_started" }],
  [11, { kind: "agent_message", id: "m2", content: text("I'll start a thread on each system, and fix the signing step here.") }],
  [10, { kind: "subthread_started", thread: INSTALLS.windows, title: "Install on Windows" }],
  [9.9, { kind: "subthread_started", thread: INSTALLS.linux, title: "Install on Linux" }],
  [9.8, { kind: "subthread_started", thread: INSTALLS.macos, title: "Install on macOS" }],
  [8, { kind: "step", id: "s1", action: "edit", subject: ".github/workflows/release.yml", status: "done", files: [{ path: ".github/workflows/release.yml", added: 12, removed: 3 }] }],
];

export const card: Made = {
  names: ["https://github.com/acme/api-server/pull/482"], title: "fix(auth): Refresh each token once",
  icon: "git-pull-request-draft", tone: "quiet", says: "Pull request #482, draft.", more: null,
  facts: [{ is: "words", spare: "acme/api-server", words: "#482" }, { is: "lines", added: 182, removed: 40 }, { is: "words", spare: "4 files", words: "" }],
  link: "https://github.com/acme/api-server/pull/482",
};

const DOCS_ARE_LIVE = 'until curl -sL https://example.com/docs/threads/ | grep -q "under the thread that started them, in the order they started"; do sleep 10; done';

const PACKAGES = ["api", "auth", "billing", "cache", "cli", "db", "docs", "email", "events", "jobs", "logs", "metrics", "mobile", "payments", "queue", "search", "storage", "sync", "ui", "web"];

const moving = (name: string, i: number) => ({ thread: `01JTHREADPACKAGE${String(i).padStart(10, "0")}`, title: `Move ${name} to the new client` });

function crowded(now: number): Scene {
  const threads = PACKAGES.map(moving);
  const made = scene("Move to the new client", [
    [30, { kind: "user_message", id: "m1", device: DESK, content: text("Move every package to the new client.") }],
    [30, { kind: "turn_started" }],
    [29, { kind: "plan", items: PACKAGES.map((name, i) => ({ text: `Review and merge \`${name}\``, status: i < 12 ? "done" : i === 12 ? "doing" : "pending" })) }],
    ...threads.map((one, i): Line => [28 - i, { kind: "subthread_started", ...one }]),
    [6, { kind: "background", tasks: [{ id: "b1", subject: "npm run dev" }] }],
    [2, { kind: "agent_message", id: "m2", content: text("Twelve are merged. I'm reading what `mobile` changed.") }],
    [0.4, { kind: "step", id: "s1", action: "run", subject: "npm test -w mobile", status: "running" }],
    [0.2, { kind: "user_message", id: "m3", device: DESK, queued: true, content: text("Leave payments for last.") }],
  ], now);
  const asks = made.subthreads![threads[13]!.thread]!;
  Object.assign(asks, { state: "needs_you", is_working: false, asks: "The old client retries a payment twice. Should the new one?" });
  return made;
}

const needsKey: Line[] = [
  [19, { kind: "user_message", id: "m1", device: DESK, content: text("Add tests for the checkout.") }],
  [19, { kind: "turn_started" }],
  [18, { kind: "step", id: "s1", action: "edit", subject: "tests/checkout.test.ts", status: "done", files: [{ path: "tests/checkout.test.ts", added: 84, removed: 0 }] }],
  [15, { kind: "agent_message", id: "a1", content: text("The tests are written. They need a key before I can run them.") }],
  [15, { kind: "secret_asked", id: "k1", name: "STRIPE_TEST_KEY", why: "The checkout tests run against Stripe's sandbox. A test key from its dashboard is enough.", minutes: 60 }],
  [15, { kind: "turn_finished", outcome: "finished", usage }],
];

const given = (until_ms: number): Line[] => [
  [3, { kind: "secret_given", id: "k1", name: "STRIPE_TEST_KEY", device: PHONE, path: "/home/mia/.meh/files/01KDXW7M3Q8ZT5VJ2N9RB6HCEA/secrets/STRIPE_TEST_KEY", until_ms }],
  [3, { kind: "turn_started" }],
  [2, { kind: "agent_message", id: "a2", content: text("Running the checkout tests now.") }],
  [1, { kind: "step", id: "s2", action: "run", subject: "npm test -- checkout", status: "running" }],
];

export function workflowAt(now: number, running = 4): WorkflowProgress {
  const at = (ago: number) => now - ago * MINUTE;
  const over = (name: string, from: number, to: number, agents: number): WorkflowStep => ({
    name, total: agents, done: agents, failed: 0, running: 0, is_over: true, began_ms: at(from), ended_ms: at(to),
    agents: Array.from({ length: agents }, (_, i) => ({ id: `${name}-${i}`, name: `group ${i + 1}`, status: "done", began_ms: at(from), ended_ms: at(to), model: "claude-opus-5-5" })),
  });
  const work: [string, AgentActivity][] = [["phones", { kind: "run", subject: "mise lint" }], ["branch", { kind: "read", subject: "crates/mehd/src/habitat/worktree.rs" }], ["desktop", { kind: "run", subject: "mise test sidebar::" }], ["skills", { kind: "search", subject: "is_left" }]];
  const runs = Array.from({ length: running }, (_, i): WorkflowAgent => {
    const [name, activity] = work[i % work.length]!;
    return { id: `r${i}`, name: i < work.length ? name : `${name} ${i}`, status: "running", began_ms: at(22 - i), model: "claude-opus-5-5", prompt: `Act on the review of your fixes. Area: ${name}.`, activity };
  });
  const ended: WorkflowAgent[] = ["lock", "gateway"].map((name) => ({ id: name, name, status: "done", began_ms: at(39), ended_ms: at(20), model: "claude-opus-5-5" }));
  const failed: WorkflowAgent = { id: "secrets", name: "secrets", status: "failed", began_ms: at(39), ended_ms: at(25), model: "claude-opus-5-5" };
  return {
    step: "Answer", count: `3 of ${running + 3} done`, running: `${running} agents running`,
    steps: [over("Design", 67, 65, 4), over("Fix", 65, 60, 9), { name: "Answer", total: running + 3, done: 3, failed: 1, running, began_ms: at(39), agents: [...runs, failed, ...ended] }, { name: "Land", total: 0, done: 0, failed: 0, running: 0, agents: [] }],
  };
}

const MERMAID_KINDS = [
  "flowchart LR\n  subgraph Device\n    W[Worker] ==> R[[Runner]]\n  end\n  W <-->|syncs| G[Gateway]\n  G --> DB[(SQLite)]\n  R -.-> X((Agent))\n  style G fill:#f96,stroke:#333\n  style X fill:#1f6feb,color:#fff\n  linkStyle 0 stroke:#e5534b",
  "stateDiagram-v2\n  state f <<fork>>\n  [*] --> f\n  f --> Idle\n  f --> Running\n  state Running {\n    Works --> Asks\n  }",
  "sequenceDiagram\n  actor U as You\n  participant G as Gateway\n  U->>+G: Send\n  Note over U,G: Kept until read\n  loop Every turn\n    G-->>-U: Events\n  end",
  "classDiagram\n  Client <|-- Phone\n  Client *-- View\n  Client : +open(thread)",
  "erDiagram\n  PROJECT ||--o{ THREAD : has\n  THREAD {\n    string id\n    string title\n  }",
  "gantt\n  title Plan\n  dateFormat YYYY-MM-DD\n  section Build\n  Design :done, a, 2027-01-01, 3d\n  Code :active, b, after a, 5d\n  section Ship\n  Review :c, after b, 2d",
  "pie title Tokens\n  \"Claude\" : 60\n  \"Codex\" : 25\n  \"Pi\" : 15",
  "mindmap\n  root((meh))\n    Gateway\n      Threads\n    Worker\n      Agents",
  "xychart-beta\n  title \"Tokens\"\n  x-axis [Mon, Tue, Wed]\n  y-axis \"k\" 0 --> 100\n  bar [20, 45, 80]\n  line [20, 45, 80]",
  "packet-beta\n  0-15: \"Source port\"\n  16-31: \"Destination port\"",
  "C4Context\n  Person(u, \"You\")\n  System(m, \"meh\")\n  Rel(u, m, \"Asks\")",
  "radar-beta\n  axis a[\"Speed\"], b[\"Cost\"], c[\"Care\"]\n  curve x[\"Claude\"]{80,40,60}\n  curve y[\"Codex\"]{50,70,80}",
];

export function scenes(now: number): Record<string, Scene> {
  const pr = { number: 482, url: "https://github.com/acme/api-server/pull/482", state: "draft", checks: "passing", changes_requested: false, status: "draft" } as const;
  const half = Math.ceil(now / (30 * MINUTE)) * 30 * MINUTE;

  const project = { id: "01JPROJECTWEB0000000000000", name: "storefront" };
  const noticed = (id: string, title: string, why: string, subthread = false): EventKind => ({ kind: "suggested", id, title, why, prompt: `${title}.`, ...(subthread && { subthread }) });
  const fixed: Line[] = [
    [9, { kind: "user_message", id: "m1", device: DESK, content: text("Fix the refresh race.") }],
    [9, { kind: "turn_started" }],
    [8, noticed("g1", "Delete the unused legacy_auth module", "Nothing has imported `legacy_auth` since March. The thread would delete it and its tests.")],
    [7, noticed("g2", "Fix the flaky logout test", "`test_logout` failed once in five runs, because it waits on the clock. The thread would make it wait for the event.", true)],
    [6, { ...noticed("g3", "Stop refreshing on each page", "The API does it now. The thread would take it out."), project } as EventKind],
    [5, { kind: "agent_message", id: "m2", content: text("Refresh happens once now, however many requests are waiting. I added a test with 32 at once.") }],
    [5, { kind: "turn_finished", outcome: "finished", usage }],
  ];
  const FOOTER = "Fix the footer on phones";
  const elsewhere: Line[] = [
    [4, { kind: "user_message", id: "m3", device: DESK, content: text("The footer overlaps the form on phones. Can you fix that?") }],
    [4, { kind: "turn_started" }],
    [3.8, { kind: "asked", id: "q1", question: `Start “${FOOTER}” in ${project.name}?`, choices: ["New thread", "Do it here"], pick: null, offer: { title: FOOTER, prompt: "Fix it", project } }],
    [3.7, { kind: "turn_finished", outcome: "finished", usage }],
  ];

  return {
    suggested: scene("Fix token refresh", fixed, now),
    offered: scene("Fix token refresh offer", [...fixed.slice(0, 2), ...fixed.slice(5), ...elsewhere], now),
    settled: scene("Fix token refresh settled", [
      ...fixed, [4.5, { kind: "suggestion_over", id: "g1", end: "started", thread: "01JTHREADLEGACY0000000000" }], [4.4, { kind: "suggestion_over", id: "g3", end: "dismissed" }],
      ...elsewhere, [3, { kind: "answered", id: "q1", answer: "New thread", device: DESK }], [3, { kind: "thread_split_off", thread: "01JTHREADFOOTER0000000000", title: FOOTER, project }],
    ], now),
    finished: { made: [card], ...scene("Fix token refresh race", [
      [14, { kind: "user_message", id: "m1", device: DESK, content: text("Two concurrent requests can both see an expired token and both refresh. Make refresh single-flight and add a test.") }],
      [14, { kind: "turn_started" }],
      [13.5, { kind: "agent_message", id: "m2", content: text("The refresh path in `auth/refresh.rs` has no guard. I'll share one in-flight refresh per account and add a test that fires 32 requests at once.") }],
      [13, { kind: "step", id: "s1", action: "read", subject: "src/auth/refresh.rs", status: "done" }],
      [12.8, { kind: "step", id: "s2", action: "search", subject: "refresh_token\\(", status: "done", result: text("src/auth/refresh.rs:41\nsrc/auth/mod.rs:12\nsrc/api/login.rs:88") }],
      [12, { kind: "step", id: "s3", action: "edit", subject: "src/auth/refresh.rs", status: "running" }],
      [11.8, { kind: "step", id: "s3", action: "edit", subject: "src/auth/refresh.rs", status: "done", files: [{ path: "src/auth/refresh.rs", added: 18, removed: 6 }], result: text("@@ -41,3 +41,5 @@\n     let key = account.id();\n-    let tok = fetch_new(account).await?;\n+    let tok = self.inflight\n+        .get_or_spawn(key, fetch_new(account))\n+        .await?;\n     self.cache.put(account, tok.clone());") }],
      [11, { kind: "subthread_started", thread: "01JTHREADWRITERACETEST0000", title: "Write race test" }],
      [6, { kind: "subthread_finished", thread: "01JTHREADWRITERACETEST0000", title: "Write race test", summary: "It added `tests/refresh_race.rs`.", end: "finished" }],
      [5, { kind: "step", id: "s4", action: "run", subject: "cargo test -p api auth::refresh", status: "done", brief: { tests: { passed: 4, failed: 0 } }, result: text("running 4 tests\ntest auth::refresh::single_flight ... ok\ntest auth::refresh::race_32 ... ok\ntest auth::refresh::expired ... ok\ntest auth::refresh::revoked ... ok\n\ntest result: ok. 4 passed; 0 failed; 0 ignored") }],
      [3, { kind: "step", id: "s5", action: "other", subject: "bench-tools.refresh_bench", status: "done", result: [app(BENCH_APP)] }],
      [1.2, { kind: "agent_message", id: "m3", content: text("Refresh is now single-flight: one call per burst instead of one per request. I opened a draft pull request.") }],
      [1, { kind: "pr_changed", pr, note: "Opened draft pull request #482." }],
      [1, { kind: "turn_finished", outcome: "finished", usage }],
    ], now, { pr }) },

    asksInLong: asking(long(now), "The queries in `billing` were never checked against the database, and 0.9 checks all of them. How should I fix the 11 that fail?", ["Check them against the dev database", "Keep them unchecked", "Leave `billing` on 0.8"], now),
    asksLast: asking(scene("Release 2.4", [
      [9, { kind: "user_message", id: "u1", device: DESK, content: text("The Mac is back online.") }],
      [9, { kind: "turn_started" }],
      [4, { kind: "agent_message", id: "a1", content: text("The Mac is awake: it refuses the connection now, instead of timing out. The Windows installer doesn't depend on it, so I'll build that meanwhile.") }],
    ], now), "Your Mac is awake and I can reach it, but I can't build there yet: it refuses SSH, and no agent account is signed in there for a thread. Either one of these is enough. Which will you do?\n\n**Remote Login:** on the Mac, System Settings > General > Sharing > Remote Login. Then, on this computer: `ssh-copy-id sam@studio-mac`, with your Mac's user name if that isn't it.\n\n**Sign in to Claude there:** in the Claude profile's settings, sign in on studio-mac. I'd then start a thread there that builds it.", ["Remote Login is on, and I ran `ssh-copy-id`", "Claude is signed in on the Mac", "Run the Release workflow on GitHub instead, once"], now),
    asksMuch: asking(scene("Settings page redesign", [
      [9, { kind: "user_message", id: "u1", device: DESK, content: text("Split settings into tabs.") }],
      [9, { kind: "turn_started" }],
      [4, { kind: "agent_message", id: "a1", content: text("Settings is one long page, and other pages link into the middle of it.") }],
    ], now), MUCH, Array.from({ length: 11 }, (_, i) => `Option ${i + 1}: move ${i + 3} modules first, and leave the rest until their owners have looked at the change and agreed to it`), now),
    question: scene("Bump sqlx to 0.9", [
      [19, { kind: "user_message", id: "m1", device: DESK, content: text("Bump sqlx to 0.9 across the workspace and fix whatever breaks.") }],
      [19, { kind: "turn_started" }],
      [18, { kind: "step", id: "s1", action: "edit", subject: "Cargo.toml", status: "done", files: ["Cargo.toml", "crates/api/Cargo.toml", "crates/db/Cargo.toml", "crates/jobs/Cargo.toml"].map((path) => ({ path, added: 1, removed: 1 })) }],
      [16, { kind: "step", id: "s2", action: "run", subject: "cargo build", status: "failed", result: text("error: `DATABASE_URL` must be set, or `cargo sqlx prepare` must have been run\n  --> crates/db/src/users.rs:14:5\n\nerror: could not compile `db` (lib) due to 2 previous errors") }],
      [6, { kind: "asked", id: "q1", question: "sqlx 0.9 removes the offline mode your CI uses (`SQLX_OFFLINE` in `ci.yml`). How should I handle it?", choices: ["Generate query data with `cargo sqlx prepare` and commit it", "Keep the macros on 0.8 for now", "Stop here, I'll look at it"], pick: 0 }],
    ], now),

    dismissed: scene("Bump sqlx to 0.9", [
      [19, { kind: "user_message", id: "m1", device: DESK, content: text("Bump sqlx to 0.9 across the workspace and fix whatever breaks.") }],
      [19, { kind: "turn_started" }],
      [18, { kind: "step", id: "s1", action: "edit", subject: "Cargo.toml", status: "done", files: ["Cargo.toml", "crates/api/Cargo.toml", "crates/db/Cargo.toml", "crates/jobs/Cargo.toml"].map((path) => ({ path, added: 1, removed: 1 })) }],
      [16, { kind: "step", id: "s2", action: "run", subject: "cargo build", status: "failed", result: text("error: `DATABASE_URL` must be set, or `cargo sqlx prepare` must have been run\n  --> crates/db/src/users.rs:14:5\n\nerror: could not compile `db` (lib) due to 2 previous errors") }],
      [6, { kind: "asked", id: "q1", question: "sqlx 0.9 removes the offline mode your CI uses (`SQLX_OFFLINE` in `ci.yml`). How should I handle it?", choices: ["Generate query data with `cargo sqlx prepare` and commit it", "Keep the macros on 0.8 for now", "Stop here, I'll look at it"], pick: 0 }],
      [2, { kind: "question_withdrawn", id: "q1", question: "How should I handle it?", dismissed: true }],
    ], now),

    answered: scene("Bump sqlx to 0.9", [
      [19, { kind: "user_message", id: "m1", device: DESK, content: text("Bump sqlx to 0.9 across the workspace and fix whatever breaks.") }],
      [19, { kind: "turn_started" }],
      [18, { kind: "step", id: "s1", action: "edit", subject: "Cargo.toml", status: "done", files: [{ path: "Cargo.toml", added: 1, removed: 1 }] }],
      [16, { kind: "step", id: "s2", action: "run", subject: "cargo build", status: "failed" }],
      [15, { kind: "agent_message", id: "a1", content: text("The build needs a database now, and CI has none.") }],
      [15, { kind: "asked", id: "q1", question: "How should CI get its query data? sqlx 0.9 removes the offline mode it uses now (`SQLX_OFFLINE` in `ci.yml`). Generated data has to be committed again whenever a query changes, and a check fails when somebody forgets. Postgres in CI needs none of that, but every run takes a minute longer.", choices: ["Generate it with `cargo sqlx prepare` and commit it", "Start Postgres in CI"], pick: 0 }],
      [14, { kind: "agent_message", id: "a2", content: text("I'd generate it. **Nothing in CI has changed yet.**\n\n| | Generated | Postgres in CI |\n| --- | --- | --- |\n| **Each run** | As fast as now | A minute longer |\n| **A changed query** | Commit its data too | Nothing to do |\n\nOnce you pick, I'll do it and open a pull request.") }],
      [14, { kind: "turn_finished", outcome: "finished", usage }],
      [3, { kind: "answered", id: "q1", answer: "Generate it with `cargo sqlx prepare` and commit it", device: PHONE }],
      [3, { kind: "turn_started" }],
      [2, { kind: "agent_message", id: "a3", content: text("Generating it now, with a check in CI that it's up to date.") }],
      [1, { kind: "step", id: "s3", action: "run", subject: "cargo sqlx prepare --workspace", status: "running" }],
    ], now),

    needsKey: scene("Test the checkout", needsKey, now),
    keyGiven: scene("Test the checkout", [...needsKey, ...given(now - 3 * MINUTE + 60 * MINUTE)], now),
    keyExpired: scene("Test the checkout", [...needsKey, ...given(now - MINUTE)], now),
    keyArchived: scene("Test the checkout", [...needsKey, ...given(now + 50 * MINUTE).slice(0, 3), [1, { kind: "turn_finished", outcome: "finished", usage }], [0.5, { kind: "archived", why: "by_hand" }]], now),
    keyDeclined: scene("Test the checkout", [...needsKey,
      [3, { kind: "secret_declined", id: "k1", name: "STRIPE_TEST_KEY", device: PHONE }],
      [3, { kind: "turn_started" }],
      [2, { kind: "agent_message", id: "a2", content: text("Then I'll leave those tests skipped, and say so in the pull request.") }],
      [2, { kind: "turn_finished", outcome: "finished", usage }],
    ], now),

    parentAnswered: scene("Bump sqlx to 0.9", [
      [19, { kind: "user_message", id: "m1", device: null, from: { thread: RELEASE, title: "Release 2.5" }, content: text("Bump sqlx to 0.9 across the workspace and fix whatever breaks.") }],
      [19, { kind: "turn_started" }],
      [15, { kind: "asked", id: "q1", question: "How should CI get its query data? sqlx 0.9 removes the offline mode it uses now.", choices: ["Generate it with `cargo sqlx prepare` and commit it", "Start Postgres in CI"], pick: 0 }],
      [14, { kind: "turn_finished", outcome: "finished", usage }],
      [13, { kind: "answered", id: "q1", answer: "Generate it with `cargo sqlx prepare` and commit it", device: DESK, from: { thread: RELEASE, title: "Release 2.5" } }],
      [13, { kind: "turn_started" }],
      [12, { kind: "agent_message", id: "a3", content: text("Generating it now, with a check in CI that it's up to date.") }],
      [12, { kind: "turn_finished", outcome: "finished", usage }],
      [2, { kind: "archived", why: "by_thread", by: { thread: RELEASE, title: "Release 2.5" } }],
    ], now),

    withdrawn: scene("Bump sqlx to 0.9", [
      [19, { kind: "user_message", id: "m1", device: DESK, content: text("Bump sqlx to 0.9 across the workspace and fix whatever breaks.") }],
      [19, { kind: "turn_started" }],
      [16, { kind: "step", id: "s1", action: "run", subject: "cargo build", status: "failed" }],
      [15, { kind: "user_message", id: "m2", device: DESK, queued: true, content: text("Can CI just start Postgres? It used to.") }],
      [14, { kind: "agent_message", id: "a1", content: text("The build needs a database now, and CI has none. I've sent you that as a question and will build the one you choose.") }],
      [14, { kind: "turn_finished", outcome: "finished", usage }],
      [14, { kind: "turn_started" }],
      [14, { kind: "question_withdrawn", id: "q1", question: "How should CI get its query data?\n\nsqlx 0.9 removes the offline mode it uses now." }],
      [14, { kind: "delivered", messages: ["m2"] }],
      [13, { kind: "agent_message", id: "a2", content: text("Checking how CI started Postgres before.") }],
      [13, { kind: "step", id: "s2", action: "run", subject: "git log -- .github/workflows/ci.yml", status: "running" }],
    ], now),

    paused: scene("Settings page redesign", [
      [70, { kind: "user_message", id: "m1", device: PHONE, content: text("Rebuild the settings page with the new form components.") }],
      [70, { kind: "turn_started" }],
      [69, { kind: "step", id: "s1", action: "read", subject: "app/settings/page.tsx", status: "done" }],
      [68.5, { kind: "step", id: "s2", action: "read", subject: "components/form.tsx", status: "done" }],
      [60, { kind: "step", id: "s3", action: "edit", subject: "app/settings/page.tsx", status: "done", files: [{ path: "app/settings/page.tsx", added: 122, removed: 87 }] }],
      [59, { kind: "agent_message", id: "m2", content: text("The page is on the new components. Next are the notification settings.") }],
      [52, { kind: "paused", window: "5-hour", until_ms: half, auto_resume: true, tries_again: false }],
      [52, { kind: "turn_finished", outcome: "interrupted", usage }],
    ], now),

    cutOff: scene("Settings page redesign", [
      [70, { kind: "user_message", id: "m1", device: PHONE, content: text("Rebuild the settings page with the new form components.") }],
      [70, { kind: "turn_started" }],
      [60, { kind: "step", id: "s1", action: "edit", subject: "app/settings/page.tsx", status: "done", files: [{ path: "app/settings/page.tsx", added: 122, removed: 87 }] }],
      [59, { kind: "paused", window: "", until_ms: now - 59 * MINUTE, auto_resume: true, tries_again: false, cut_off: "agent" }],
      [59, { kind: "resumed" }],
      [58, { kind: "turn_started" }],
      [57, { kind: "agent_message", id: "m2", content: text("The page is on the new components. Next are the notification settings.") }],
      [2, { kind: "step", id: "s2", action: "run", subject: "npm run e2e", status: "running" }],
      [1, { kind: "paused", window: "", until_ms: now - MINUTE, auto_resume: true, tries_again: false, cut_off: "meh" }],
    ], now),

    planUsedUp: scene("Speed up the search page", [
      [70, { kind: "user_message", id: "m1", device: DESK, content: text("Search takes two seconds. Find out why and fix it.") }],
      [70, { kind: "turn_started" }],
      [69, { kind: "step", id: "s1", action: "read", subject: "src/search/query.ts", status: "done" }],
      [60, { kind: "agent_message", id: "m2", content: text("Every key press runs the whole query. I'll wait until you stop typing, then cache the results.") }],
      [52, { kind: "paused", window: "", until_ms: now - 22 * MINUTE, auto_resume: true, tries_again: true }],
      [52, { kind: "turn_finished", outcome: "interrupted", usage }],
      [22, { kind: "resumed" }],
      [22, { kind: "turn_started" }],
      [22, { kind: "paused", window: "", until_ms: now + 8 * MINUTE, auto_resume: true, tries_again: true }],
      [22, { kind: "turn_finished", outcome: "interrupted", usage }],
    ], now),

    signedOut: scene("Trim the build image", [
      [22, { kind: "user_message", id: "m1", device: DESK, content: text("The build image is 2 GB. Find out what's in it and get it under 500 MB.") }],
      [22, { kind: "turn_started" }],
      [21, { kind: "step", id: "s1", action: "read", subject: "Dockerfile", status: "done" }],
      [20, { kind: "step", id: "s2", action: "run", subject: "docker history api-server", status: "done" }],
      [19, { kind: "agent_message", id: "m2", content: text("Most of it is the toolchain, which only the first stage needs. I'll copy just the binary into the last one.") }],
      [18, { kind: "sign_in_needed", text: "Sign in to Claude on linux-02 again", told: false }],
      [18, { kind: "turn_finished", outcome: "interrupted", usage }],
    ], now),

    running: scene("Rate limiter for login", [
      [3, { kind: "user_message", id: "m1", device: DESK, content: text("Add a rate limiter to /login: 5 attempts per minute per IP.") }],
      [3, { kind: "turn_started" }],
      [2.5, { kind: "agent_message", id: "m2", content: text("I'll look at how the other limits are done first.") }],
      [2.2, { kind: "step", id: "h", action: "other", subject: "Find existing limits", status: "running" }],
      [2, { kind: "step", id: "h1", action: "read", subject: "src/middleware/limits.ts", status: "done", helper: "h" }],
      [2, { kind: "step", id: "h2", action: "read", subject: "src/middleware/index.ts", status: "done", helper: "h" }],
      [1.9, { kind: "step", id: "h3", action: "search", subject: "rateLimit", status: "done", helper: "h" }],
      [1.8, { kind: "step", id: "h", action: "other", subject: "Find existing limits", status: "done", result: text("They are all in `limits.ts`.") }],
      [1.5, { kind: "step", id: "s1", action: "edit", subject: "src/routes/login.ts", status: "done", files: [{ path: "src/routes/login.ts", added: 24, removed: 2 }] }],
      [0.4, { kind: "step", id: "s2", action: "run", subject: "npm test -- login", status: "running" }],
    ], now, {}, {
      message: "live1",
      text: "The limiter works, with **one catch**: behind the proxy every request has the same IP, so I read `X-Forwarded-For` instead.\n\n```ts\nconst ip = request.headers.get(\"x-forwarded-for\")?.split(\",\")[0] ?? request.ip;\n```\n\nThree things to know:\n\n1. It counts per IP, not per account.\n2. A blocked request gets a 429 with `Retry-After`.\n3. Counts live in memory, so they reset on deploy.",
    }),

    delegated: scene("Settings page redesign", [
      [30, { kind: "user_message", id: "m1", device: DESK, content: text("Make the settings page follow the system's dark mode.") }],
      [30, { kind: "turn_started" }],
      [29, { kind: "step", id: "s1", action: "edit", subject: "src/theme.css", status: "done", files: [{ path: "src/theme.css", added: 22, removed: 8 }, { path: "src/Settings.tsx", added: 18, removed: 4 }] }],
      [28, { kind: "agent_message", id: "m2", content: text("Dark mode now uses the shared tokens, so every page follows the system setting.") }],
      [27.95, { kind: "turn_finished", outcome: "finished", usage }],
      [2.2, { kind: "user_message", id: "m3", device: DESK, content: text("Split settings into tabs, keep the selected tab in the URL, and check it on a phone-sized screen.") }],
      [2.2, { kind: "turn_started" }],
      [2.1, { kind: "agent_message", id: "m4", content: text("Settings is one long page in `Settings.tsx`. I'll split it into four tabs and read the tab from the URL.") }],
      [2, { kind: "step", id: "s2", action: "read", subject: "src/Settings.tsx", status: "done" }],
      [1.8, { kind: "step", id: "s3", action: "search", subject: "useSearchParams", status: "done" }],
      [1.5, { kind: "subthread_started", thread: "01JTHREADPHONESIZECHECK000", title: "Phone-size check" }],
      [1.2, { kind: "replied", id: "r1", content: text("Splitting it into four tabs now. Old `/settings/profile` links will redirect, so nothing breaks. A subthread is checking the phone layout.") }],
      [0.8, { kind: "step", id: "s4", action: "edit", subject: "src/Settings.tsx", status: "done", files: [{ path: "src/Settings.tsx", added: 190, removed: 136 }] }],
      [0.3, { kind: "step", id: "s5", action: "run", subject: "npm test", status: "running" }],
    ], now),

    handedOut: scene("Release 2.5", [...handedOut,
      [6, { kind: "subthread_finished", thread: INSTALLS.windows, title: "Install on Windows", summary: "Installs and updates. SmartScreen warns once.", end: "finished" }],
      [1, { kind: "step", id: "s2", action: "run", subject: "./dev test", status: "running" }],
    ], now),

    heardBack: scene("Release 2.5", [...handedOut,
      [6, { kind: "step", id: "s2", action: "run", subject: "./dev test", status: "done" }],
      [6, { kind: "subthread_finished", thread: INSTALLS.windows, title: "Install on Windows", summary: "Installs and updates. SmartScreen warns once.", end: "finished" }],
      [5, { kind: "agent_message", id: "m3", content: text("Windows works. I'm testing the updater while the other two are going.") }],
      [1, { kind: "step", id: "s3", action: "run", subject: "./dev test updater", status: "running" }],
    ], now),

    handedBack: scene("Release 2.5", [...handedOut,
      [6, { kind: "subthread_finished", thread: INSTALLS.windows, title: "Install on Windows", summary: "Installs and updates. SmartScreen warns once.", end: "finished" }],
      [5, { kind: "subthread_finished", thread: INSTALLS.macos, title: "Install on macOS", summary: "The build isn't notarized, so macOS won't open it. The release job skips that step when [`APPLE_ID`](.github/workflows/release.yml:88) isn't set.", end: "finished" }],
      [4, { kind: "waiting", id: "w1", for: { what: "threads", threads: [INSTALLS.linux] }, text: "\"Install on Linux\"", until_ms: now + 56 * MINUTE }],
      [4, { kind: "agent_message", id: "m3", content: text("Windows works, and macOS needs notarizing. Linux is still going.") }],
      [4, { kind: "turn_finished", outcome: "finished", usage }],
      [2, { kind: "subthread_finished", thread: INSTALLS.linux, title: "Install on Linux", summary: "The .deb installs. The tarball has no updater.", end: "finished" }],
      [2, { kind: "wait_over", id: "w1", end: "happened", note: "\"Install on Linux\" is finished." }],
      [2, { kind: "turn_started" }],
      [1.5, { kind: "step", id: "s3", action: "edit", subject: ".github/workflows/release.yml", status: "done", files: [{ path: ".github/workflows/release.yml", added: 2, removed: 9 }] }],
      [1, { kind: "agent_message", id: "m4", content: text("Linux works from the .deb, so I dropped the tarball from the release.") }],
      [1, { kind: "turn_finished", outcome: "finished", usage }],
    ], now),

    needsYou: {
      ...scene("Release 2.5", [...handedOut,
        [6, { kind: "subthread_finished", thread: INSTALLS.windows, title: "Install on Windows", summary: "Installs and updates. SmartScreen warns once.", end: "finished" }],
        [5, { kind: "agent_message", id: "m3", content: text("Windows works. The other two are still going.") }],
        [5, { kind: "turn_finished", outcome: "finished", usage }],
      ], now),
      subthreads: {
        [INSTALLS.windows]: { title: "Install on Windows", began_ms: now - 10 * MINUTE, state: "quiet", is_working: false, is_away: false, asks: null, device: { name: "surface-07", icon: "system-windows" }, profile: { name: "Codex", icon: "agent-codex" }, project: null, pr: { icon: "git-pull-request", tone: "failed", words: "#491", says: "Pull request #491, checks failed", is_many: false, each: [{ number: 491, title: "Sign the Windows installer", is_open: true, url: "https://github.com/acme/api-server/pull/491", icon: "git-pull-request", tone: "failed", status: "Checks failed", says: "Pull request #491, checks failed" }] } },
        [INSTALLS.linux]: { title: "Install on Linux", began_ms: now - 9.9 * MINUTE, state: "later", is_working: false, is_away: false, asks: null, device: null, profile: null, project: { name: "acme-installer", icon: { kind: "monogram", label: "AI", tint: 1 } }, pr: null },
        [INSTALLS.macos]: { title: "Install on macOS", began_ms: now - 9.8 * MINUTE, state: "needs_you", is_working: false, is_away: false, asks: "Which certificate should sign the installer?", device: { name: "mac-mini", icon: "system-mac" }, profile: { name: "Claude (Work)", icon: "agent-claude" }, project: { name: "acme-installer", icon: { kind: "monogram", label: "AI", tint: 1 } }, pr: null },
      },
    },

    crowded: crowded(now),
    manyResults: scene("Move to the new client", [
      [30, { kind: "user_message", id: "m1", device: DESK, content: text("Move every package to the new client.") }],
      [30, { kind: "turn_started" }],
      ...PACKAGES.map((name, i): Line => [28, { kind: "subthread_started", ...moving(name, i) }]),
      [27, { kind: "agent_message", id: "m2", content: text("Each package has a subthread now.") }],
      [27, { kind: "turn_finished", outcome: "finished", usage }],
      ...PACKAGES.map((name, i): Line => [22 - i, { kind: "subthread_finished", ...moving(name, i), ...(name === "billing" ? { summary: "Failed: No space left on device", end: "failed" } : { summary: `\`${name}\` uses the new client, and its tests pass.`, end: "finished" }) }]),
    ], now),

    yourTurn: scene("Release 2.5", [...handedOut,
      [9, { kind: "waiting", id: "w1", for: { what: "threads", threads: [INSTALLS.linux] }, text: "\"Install on Linux\"", until_ms: now + 56 * MINUTE }],
      [9, { kind: "agent_message", id: "m3", content: text("All three are going. I'll put the release together from what they find.") }],
      [9, { kind: "turn_finished", outcome: "finished", usage }],
      [7, { kind: "wait_over", id: "w1", end: "happened", note: "\"Install on Linux\" is finished." }],
      [7, YOUR_TURN],
      [7, { kind: "subthread_finished", thread: INSTALLS.linux, title: "Install on Linux", summary: "The .deb installs. The tarball has no updater.", end: "finished" }],
      [6, { kind: "subthread_finished", thread: INSTALLS.windows, title: "Install on Windows", summary: "Installs and updates. SmartScreen warns once.", end: "finished" }],
      [5, { kind: "user_message", id: "t1", device: null, queued: true, from: { thread: ANALYSIS, title: "Analyze architecture pain points in commits" }, content: text('From the thread "Analyze architecture pain points in commits", not the person:\n\nThe typed replies are on `main` as f7482e7, so the split of `gateway.rs` can go ahead. What moved:\n\n- Requests and what each one answers are in `crates/meh-link/src/api/`: `order.rs`, `ask.rs` and `for_thread.rs`.\n- In `gateway.rs`, `order` sends a typed request to a worker and returns its reply. `ask_worker` does the same for a command.\n- The audit wording for commands is `describe()` beside each command.\n\n#100 has not landed. I would land it before the split, so it isn\'t rebased twice.') }],
      [5, { kind: "delivered", messages: ["t1"] }],
      [5, YOUR_TURN],
      [3, { kind: "subthread_finished", thread: INSTALLS.macos, title: "Install on macOS", summary: "The build isn't notarized, so macOS won't open it.", end: "finished" }],
    ], now),

    messages: scene("Release 2.5", [...handedOut,
      [7, { kind: "thread_told", thread: INSTALLS.linux, title: "Install on Linux", message: "Use the .deb, not the tarball.\n\nIt has the updater.", files: [file("meh_2.5_amd64.deb", 38_400_000)] }],
      [6, { kind: "user_message", id: "t1", device: null, from: { thread: INSTALLS.macos, title: "Install on macOS" }, content: [file("install.log", 48_200), file("Screenshot of the warning macOS shows the first time it opens.png", 412_000), file("meh.dmg", 41_900_000), ...text('From the thread "Install on macOS", not the person:\n\nThe build isn\'t notarized. Is that expected?')] }],
      [5, { kind: "thread_read", thread: INSTALLS.windows, title: "Install on Windows" }],
      [4, { kind: "thread_stopped", thread: INSTALLS.macos, title: "Install on macOS" }],
      [4, { kind: "subthread_finished", thread: INSTALLS.macos, title: "Install on macOS", summary: "Stopped.", end: "stopped" }],
      [3, { kind: "user_message", id: "t2", device: null, queued: true, from: { thread: INSTALLS.linux, title: "Install on Linux" }, content: text('From the thread "Install on Linux", not the person:\n\nThe .deb installs. Do you want the tarball checked too?') }],
    ], now),

    heard: scene("Fix the settings test", [
      [30, { kind: "user_message", id: "m1", device: DESK, content: text("Fix the settings test and push it.") }],
      [30, { kind: "turn_started" }],
      [20, { kind: "agent_message", id: "m2", content: text("This is a known flaky test: #112 says it fails on a busy computer, and the load here is above 30. The other 103 browser tests passed, so I'm running the whole check once more. I'll push only if it passes.") }],
      [18, { kind: "user_message", id: "t1", device: null, from: { thread: INSTALLS.macos, title: "Analyze wasted time across meh session transcripts" }, content: text("FYI from the thread that pushed acd7b0a to `main`: the built pages `crates/meh-app/assets/conversation.html` and `shown.html` are no longer committed. The app builds them from `web/conversation` when it's compiled. If you changed them, you get one last conflict when you rebase: `git rm` the file, and keep your changes in `web/conversation/src`. Nothing to build or commit for it after that.") }],
      [17, { kind: "agent_message", id: "m3", content: text("That's already sorted here: I'm rebased onto `acd7b0a`, and my change has only the sources, not the built pages. The full check is still running.") }],
      [12, { kind: "user_message", id: "t2", device: null, from: { thread: INSTALLS.linux, title: "Install on Linux" }, content: text(`Three things broke on Linux:\n\n1. The \`.deb\` has no icon.\n2. The tarball has no updater.\n3. \`mehd\` starts before the network is up.\n\n\`\`\`sh\nsystemctl --user status mehd\njournalctl --user -u mehd -n 50\n\`\`\`\n\nI fixed the first. ${"The other two need a decision about how we package it. ".repeat(4)}`) }],
      [11, { kind: "thread_told", thread: INSTALLS.linux, title: "Install on Linux", message: "Leave the tarball alone." }],
      [10, { kind: "user_message", id: "t3", device: null, content: [...text("It should look like this."), shot(0)] }],
      [9, { kind: "agent_message", id: "m4", content: text("Pushed. The check passed the second time.") }],
      [9, { kind: "turn_finished", outcome: "finished", usage }],
    ], now),

    task: tasked(scene("Install on Linux", [
      [8, { kind: "user_message", id: "t1", device: null, from: { thread: RELEASE, title: "Release 2.5" }, content: text("Check that meh 2.5 installs on Linux, from the `.deb` and from the tarball, on a computer that never had it.\n\n- Install it, start `mehd`, and open the app once.\n- Update from 2.4 to 2.5, and see that threads survive.\n- Fix what's broken in `scripts/package-linux.sh`, and only there.\n\nDon't publish anything. Say what you tried, what broke and what you changed.") }],
      [8, { kind: "turn_started" }],
      [7, { kind: "agent_message", id: "m1", content: text("I'll start with the `.deb` in a clean container.") }],
      [6, { kind: "step", id: "s1", action: "run", subject: "docker run --rm -it debian:13", status: "done" }],
      [5, { kind: "user_message", id: "t2", device: null, from: { thread: RELEASE, title: "Release 2.5" }, content: text("Leave the tarball out. Nobody downloads it.") }],
      [4, { kind: "step", id: "s2", action: "run", subject: "./scripts/package-linux.sh", status: "running" }],
    ], now)),

    longTask: tasked(scene("Install on Windows", [
      [8, { kind: "user_message", id: "t1", device: null, from: { thread: RELEASE, title: "Release 2.5" }, content: text(`## Goal\n\nCheck that meh 2.5 installs on Windows.\n\n## Steps\n\n${Array.from({ length: 5 }, (_, i) => `${i + 1}. Install it the ${["first", "second", "third", "fourth", "fifth"][i]} way, and write down what Windows warns about.`).join("\n")}\n\n\`\`\`powershell\n.\\meh-setup.exe /S\nGet-Process mehd\n\`\`\`\n\nThen remove it, and see what stays behind.`) }],
      [8, { kind: "turn_started" }],
      [7, { kind: "agent_message", id: "m1", content: text("I'll start with a clean account.") }],
    ], now)),

    cutShort: scene("Release 2.5", [...handedOut,
      [6, { kind: "subthread_finished", thread: INSTALLS.windows, title: "Install on Windows", summary: "Installs and updates. SmartScreen warns once.", end: "finished" }],
      [4, { kind: "subthread_finished", thread: INSTALLS.linux, title: "Install on Linux", summary: "Failed: No space left on device", end: "failed" }],
      [3, { kind: "subthread_finished", thread: INSTALLS.macos, title: "Install on macOS", summary: "Stopped.", end: "stopped" }],
      [2, { kind: "agent_message", id: "m3", content: text("Windows works. Linux ran out of disk, so I couldn't check it.") }],
      [2, { kind: "turn_finished", outcome: "finished", usage }],
    ], now),

    quiet: scene("Release 2.5", [
      [40, { kind: "user_message", id: "m1", device: DESK, content: text("Open a pull request for 2.5 and keep an eye on its checks.") }],
      [40, { kind: "turn_started" }],
      [39, { kind: "step", id: "s1", action: "edit", subject: "CHANGELOG.md", status: "done", files: [{ path: "CHANGELOG.md", added: 14, removed: 1 }] }],
      [38, { kind: "pr_changed", pr: { ...pr, state: "open", checks: "pending", status: "checks_run" }, note: "Opened pull request #482." }],
      [38, { kind: "waiting", id: "w0", for: { what: "checks" }, text: "checks on #482", until_ms: now + 60 * MINUTE }],
      [37.9, { kind: "agent_message", id: "m2", content: text("It's open. I'll tell you if a check fails.") }],
      [37.8, { kind: "turn_finished", outcome: "finished", usage }],
      [15.8, { kind: "pr_changed", pr: { ...pr, state: "open", status: "ready" }, note: "Checks on #482 passed." }],
      [15.8, { kind: "wait_over", id: "w0", end: "happened", note: "" }],
      [15.8, { kind: "turn_started" }],
      [15.7, { kind: "step", id: "s2", action: "run", subject: "gh pr checks 482", status: "done" }],
      [15.6, { kind: "agent_message", id: "m3", content: text("Checks are green; waiting on review.") }],
      [15.5, { kind: "turn_finished", outcome: "finished", usage, nothing_for_you: true }],
    ] as Line[], now, { pr: { ...pr, state: "open", status: "ready" } }),

    onItsOwn: scene("Add devices in the app", [
      [30, { kind: "user_message", id: "m1", device: DESK, content: text("Let people add a device from the app. Check it with a hundred of them, and get it reviewed.") }],
      [30, { kind: "turn_started" }],
      [29.8, { kind: "agent_message", id: "a1", content: text("I'll look at how a device joins today first.") }],
      [29.6, { kind: "step", id: "s1", action: "read", subject: "crates/meh-app/src/devices.rs", status: "done" }],
      [29.4, { kind: "step", id: "s2", action: "search", subject: "join_code", status: "done" }],
      [29.2, { kind: "agent_message", id: "a2", content: text("The code to join exists already, but only the command line shows it. I'll put it in a dialog, and leave how it's made alone.") }],
      [28, { kind: "step", id: "s3", action: "edit", subject: "crates/meh-app/src/devices.rs", status: "done", files: [{ path: "crates/meh-app/src/devices.rs", added: 64, removed: 9 }] }],
      [27, { kind: "agent_message", id: "a3", content: text("The dialog is in, and the tests are running in the background. Next I'll wait for them.") }],
      [27, { kind: "turn_finished", outcome: "finished", usage }],
      [24, { kind: "turn_started" }],
      [23.8, { kind: "step", id: "s4", action: "run", subject: "git log main..origin/main", status: "done" }],
      [23.6, { kind: "agent_message", id: "a4", content: text("One test failed, and it's my new one: it looked for the bell before the list was there.") }],
      [23.4, { kind: "step", id: "s5", action: "edit", subject: "crates/meh-app/tests/devices.rs", status: "done", files: [{ path: "crates/meh-app/tests/devices.rs", added: 3, removed: 1 }] }],
      [23.2, { kind: "waiting", id: "w0", for: { what: "time" }, text: "15 minutes", until_ms: now - 8 * MINUTE }],
      [23.1, { kind: "agent_message", id: "a5", content: text("1,041 of 1,042 affected tests passed. The one failure was my new test, and it's running again now, followed by the lint. After that I'll commit and start the review.") }],
      [23, { kind: "turn_finished", outcome: "finished", usage }],
      [8, { kind: "wait_over", id: "w0", end: "happened", note: "15 minutes passed." }],
      [8, { kind: "turn_started" }],
      [7.95, { kind: "step", id: "s6", action: "run", subject: "git fetch", status: "done" }],
      [7.9, { kind: "agent_message", id: "a6", content: text("The app is still compiling, and main hasn't moved. I'll carry on when the build or the review is done.") }],
      [7.9, { kind: "turn_finished", outcome: "finished", usage }],
      [3, { kind: "turn_started" }],
      [2.9, { kind: "agent_message", id: "a7", content: text("The build is done. I'll open it with a hundred devices and look at how the list scrolls.") }],
      [2.5, { kind: "step", id: "s7", action: "run", subject: "./dev look --mock crowded", status: "done" }],
      [1.5, { kind: "agent_message", id: "a8", content: text("The list holds up. One more view is left to check: the step that shows a command to copy.") }],
      [1, { kind: "step", id: "s8", action: "run", subject: "./dev look --mock joining", status: "running" }],
    ], now),

    timers: scene("Harness audit", [
      [130, { kind: "user_message", id: "m1", device: DESK, content: text("Run the full check, and tell me when it's done.") }],
      [130, { kind: "turn_started" }],
      [129, { kind: "waiting", id: "w0", for: { what: "time" }, text: "60 minutes", until_ms: now - 69 * MINUTE }],
      [128, { kind: "agent_message", id: "m2", content: text("It's running. I'll look again in an hour.") }],
      [128, { kind: "turn_finished", outcome: "finished", usage }],
      [69, { kind: "wait_over", id: "w0", end: "happened", note: "60 minutes passed." }],
      [69, { kind: "turn_started" }],
      [68.9, { kind: "step", id: "s1", action: "run", subject: "tail check.log", status: "done" }],
      [68.8, { kind: "waiting", id: "w1", for: { what: "time" }, text: "60 minutes", until_ms: now - 9 * MINUTE }],
      [68.8, { kind: "agent_message", id: "m3", content: text("Still running; checking again in an hour.") }],
      [68.7, { kind: "turn_finished", outcome: "finished", usage, nothing_for_you: true }],
      [30, { kind: "user_message", id: "m4", device: DESK, content: text("Is it done?") }],
      [30, { kind: "turn_started" }],
      [29.8, { kind: "agent_message", id: "m5", content: text("Yes. All of it passed.") }],
      [29.8, { kind: "turn_finished", outcome: "finished", usage }],
      [9, { kind: "wait_over", id: "w1", end: "happened", note: "60 minutes passed." }],
      [9, { kind: "turn_started" }],
      [8.9, { kind: "turn_finished", outcome: "finished", usage, nothing_for_you: true }],
    ] as Line[], now),

    widgets: {
      ...scene("Latest Sentry issues", [
        [3, { kind: "user_message", id: "m1", device: DESK, content: text("show me the latest issue from sentry") }],
        [3, { kind: "turn_started" }],
        [2.8, { kind: "step", id: "s1", action: "other", subject: "sentry.search_issues", status: "done" }],
        [2.5, { kind: "step", id: "s2", action: "other", subject: "sentry.get_issue_details", status: "done" }],
        [2.2, { kind: "agent_message", id: "m2", content: text("From the `meh-21` / `meh` Sentry project:\n\n**Most recently seen: MEH-S** — `couldn't delete what's left of worktrees: Io(Os { code: 2, kind: NotFound })` (23 events, 1 user, last seen 16:26 UTC).") }],
        [2.1, { kind: "turn_finished", outcome: "finished", usage }],
      ], now),
      widgets: {
        "4": {
          title: "6 issues · is:unresolved",
          link: { label: "Open in Sentry", url: "https://acme.sentry.io/issues/?query=is%3Aunresolved" },
          blocks: [
            {
              block: "rows",
              rows: [
                { title: "couldn't delete what's left of worktrees: Io(Os { code: 2, kind: NotFound, message: ... })", tone: "bad", mono: false, detail: "MEH-S · meh · drop_glue<T>", indent: 0, says: "23 events · 1 user", url: "https://acme.sentry.io/issues/1" },
                { title: "couldn't tell when a worktree was used: Git(Git(...))", tone: "bad", mono: false, detail: "MEH-V · meh · Janitor::does", indent: 0, says: "8 events · 1 user", url: "https://acme.sentry.io/issues/2" },
                { title: "extension render timed out after 2000ms on get_trace_details", tone: "warn", mono: false, detail: "MEH-R · meh · widgets::render", indent: 0, says: "5 events · 2 users", url: "https://acme.sentry.io/issues/3" },
                { title: "SSE stream dropped before CaughtUp on wake from sleep", tone: "bad", mono: false, detail: "MEH-Q · meh · following::goes", indent: 0, says: "4 events · 1 user", url: "https://acme.sentry.io/issues/4" },
                { title: "SQLite busy timeout while flushing local cache", tone: "bad", mono: false, detail: "MEH-P · meh · local::update", indent: 0, says: "3 events · 1 user", url: "https://acme.sentry.io/issues/5" },
                { title: "connector refresh returned 429 rate limited", tone: "warn", mono: false, detail: "MEH-N · meh · oauth::refresh", indent: 0, says: "2 events · 1 user", url: "https://acme.sentry.io/issues/6" },
              ],
            },
            { block: "quiet", text: "Showing 6 of 24 issues." },
          ],
        },
        "5": {
          title: "MEH-S · couldn't delete what's left of worktrees: Io(Os { code: 2, kind: NotFound, message: \"No such file or directory\" })",
          link: { label: "Open in Sentry", url: "https://acme.sentry.io/issues/1" },
          blocks: [
            {
              block: "stats",
              stats: [
                { label: "Events", value: "23" },
                { label: "Users", value: "1" },
                { label: "Status", value: "Unresolved", detail: "escalating", tone: "bad" },
              ],
            },
            {
              block: "facts",
              rows: [
                ["Culprit", "drop_glue<T>"],
                ["Location", "crates/mehd/src/outpost/janitor.rs:201"],
                ["Release", "meh@0.4.0"],
                ["Last seen", "2026-12-28 16:26 UTC"],
                ["Project", "meh"],
                ["Environment", "stable"],
                ["First seen", "2026-12-27 18:26 UTC"],
              ],
              code: ["Culprit", "Location", "Release"],
            },
          ],
        },
      },
    },

    everything: scene("Everything the page can show", [
      [2000, { kind: "user_message", id: "m1", device: DESK, content: [...text("Here's the chart from staging.\nWhat's wrong with it? See https://example.com/dash?a=1 and\n\n```\n# not a heading\nerror: *not emphasis*\n```"), { type: "image", mime: "image/svg+xml", data: { text: CHART }, name: "staging.png" }] }],
      [2000, { kind: "turn_started" }],
      [1999, { kind: "step", id: "s1", action: "run", subject: "cargo bench --bench refresh", status: "done", result: [...text("refresh/burst  time: [1.02 ms 1.04 ms 1.07 ms]"), { type: "image", mime: "image/svg+xml", data: { blob: { id: "blob-chart", bytes: 48_000 } }, name: "burst.svg" }] }],
      [1998, { kind: "agent_message", id: "m2", content: text("## What I found\n\nThe drop at the right is the fix landing. **Three** things stand out, and [the runbook](https://example.com/runbook) covers two:\n\n- Refreshes fall from 32 to 1\n  - only on hosts with the new build\n  - the rest follow on Thursday\n- [x] Latency is flat\n- [ ] Errors need a second look in [`refresh.rs`](src/auth/refresh.rs:41)\n\n| Host | Before | After |\n| :--- | ---: | ---: |\n| atlas | 32 | 1 |\n| build-02 | 31 | 1 |\n\n> A single-flight refresh means one caller does the work and the rest wait for it.\n\n```diff\n@@ -41 +41 @@\n-let tok = fetch_new(account).await?;\n+let tok = self.inflight.get_or_spawn(key).await?;\n```\n\n---\n\nThat's *all* of it.") }],
      [1997, { kind: "shown", by: "show", content: [
        { type: "resource", uri: "file:///repo/bench.csv", mime: "text/csv", data: { text: "host,p50,p99,\"note, if any\"\natlas,1.02,1.31,\nbuild-02,1.04,1.90,\"slow, \"\"cold\"\" cache\"\n" } },
        { type: "resource", uri: "file:///repo/refresh.log", mime: "text/plain", data: { blob: { id: "blob-log", bytes: 38_000 } } },
        { type: "resource_link", uri: "https://example.com/report.pdf", name: "Load test report", mime: "application/pdf" },
        { type: "structured", value: { hosts: ["atlas", "build-02"], burst: 32, ok: true } },
        { type: "resource", uri: "ui://show/preview.html", mime: "text/html", data: { text: "<!doctype html><style>body{font:14px system-ui;padding:16px;background:#fff;color:#111}</style><h3>A page the agent made</h3><p>It runs in a frame, with no network.</p>" } },
      ] }],
      [1996, { kind: "shown", by: "show", content: [
        chart("Refreshes per second", { type: "line", labels: Array.from({ length: 24 }, (_, i) => `${String(i).padStart(2, "0")}:00`), series: [
          { name: "atlas", values: [30, 31, 29, 33, 32, 34, 31, 30, 28, 12, 4, 2, 1, 1, 1, 2, 1, 1, 1, 1, 2, 1, 1, 1] },
          { name: "build-02", values: [22, 24, 23, 25, 21, 26, 24, 25, 23, 20, null, null, 9, 5, 3, 2, 2, 1, 2, 2, 1, 1, 1, 1] },
        ] }),
        chart("Median by burst size", { type: "bar", labels: ["1", "8", "16", "32", "64"], series: [{ name: "Before", values: [1.1, 4.2, 9.8, 21, 43] }, { name: "After", values: [1.0, 1.1, 1.1, 1.2, 1.4] }] }),
        chart("Slowest tests", { type: "bar", labels: ["auth::refresh::burst_of_thirty_two", "db::migrations::from_empty", "api::login"], series: [{ name: "Seconds", values: [12.4, 8.1, 0.9] }] }),
      ] }],
      [1990, { kind: "asked", id: "q1", question: "How should I handle sqlx 0.9 dropping offline mode?", choices: ["Generate query data and commit it", "Keep 0.8"], pick: 0 }],
      [1985, { kind: "answered", id: "q1", answer: "Generate query data and commit it", device: PHONE }],
      [1980, { kind: "asked", id: "q2", question: "Which branch should this land on?", choices: ["main"], pick: null }],
      [1975, { kind: "answered", id: "q2", answer: "release/2.4, then main", device: DESK }],
      [1970, { kind: "note", text: "Moved from `atlas` to `build-02`." }],
      [1960, { kind: "model_changed", choice: { model: "claude-sonnet-5-5", effort: "medium" } }],
      [1955, { kind: "paused", window: "5-hour", until_ms: now - 1900 * MINUTE, auto_resume: true, tries_again: false }],
      [1955, { kind: "turn_finished", outcome: "interrupted", usage }],
      [1899, { kind: "resumed" }],
      [1899, { kind: "turn_started" }],
      [1890, { kind: "step", id: "s2", action: "run", subject: "npm run e2e", status: "running" }],
      [1880, { kind: "turn_finished", outcome: "interrupted", usage }],
      [60, { kind: "user_message", id: "m3", device: null, content: text("The **docs** thread needs the new option name. Is it `single_flight`?") }],
      [60, { kind: "turn_started" }],
      [58, { kind: "step", id: "s3", action: "run", subject: "cargo test --workspace", status: "failed", brief: { tests: { passed: 40, failed: 2 } }, result: text("test result: FAILED. 40 passed; 2 failed; 0 ignored") }],
      [57, { kind: "turn_finished", outcome: "failed", error: "The model is overloaded. Try again in a minute.", usage }],
      [30, { kind: "pr_changed", pr: { ...pr, state: "open", status: "ready" }, note: "maria approved #482." }],
      [20, { kind: "pr_changed", pr: { ...pr, state: "open", checks: "failing", status: "checks_fail" }, note: "Checks fail on #482: `test (linux)`." }],
      [15, { kind: "asked", id: "q3", question: "Should I look into the Linux failure?", choices: [], pick: null }],
      [10, { kind: "turn_finished", outcome: "finished", usage }],
    ], now, { pr: { ...pr, state: "open", checks: "failing", status: "checks_fail" } }),

    arriving: {
      ...scene("Watch things arrive", [
        [1, { kind: "user_message", id: "m1", device: DESK, content: text("Bump sqlx to 0.9, and open a pull request when it builds.") }],
        [1, { kind: "turn_started" }],
      ], now),
      then: [
        { kind: "agent_message", id: "a1", content: text("I'll start with what breaks.") },
        { kind: "step", id: "s1", action: "read", subject: "Cargo.toml", status: "done" },
        { kind: "step", id: "s2", action: "run", subject: "cargo build", status: "running" },
        { kind: "step", id: "s2", action: "run", subject: "cargo build", status: "done", result: text("    Finished `dev` profile in 4.1s") },
        { kind: "asked", id: "q1", question: "sqlx 0.9 has no offline mode. How should CI get its query data?", choices: ["Generate it with `cargo sqlx prepare`", "Start Postgres in CI"], pick: 0 },
        { kind: "answered", id: "q1", answer: "Start Postgres in CI", device: PHONE },
        { kind: "pr_changed", pr: { ...pr, checks: "failing", status: "checks_fail" }, note: "Checks failed on #482: `test (linux)`." },
        { kind: "paused", window: "5-hour", until_ms: half, auto_resume: true, tries_again: false },
        { kind: "pr_changed", pr: { ...pr, state: "merged", status: "merged" }, note: "Merged #482." },
        { kind: "turn_finished", outcome: "finished", usage },
      ],
    },

    queue: scene("Search in settings", [
      [4.2, { kind: "user_message", id: "m1", device: DESK, content: text("Add a search field to the settings page. It should find a setting by its name and by what it does.") }],
      [4.2, { kind: "turn_started" }],
      [4.1, { kind: "agent_message", id: "m2", content: text("The settings are in three files, so I'll make one list of them first and search that.") }],
      [4, { kind: "plan", items: [{ text: "Make one list of all settings", status: "done" }, { text: "Search it by name and description", status: "done" }, { text: "Add the field to `Settings.tsx`", status: "doing" }, { text: "Keep the search in the address", status: "pending" }, { text: "Test it with a keyboard", status: "pending" }] }],
      [3.8, { kind: "step", id: "s1", action: "read", subject: "/home/you/src/app/settings/general.tsx", status: "done" }],
      [3.7, { kind: "step", id: "s2", action: "read", subject: "/home/you/src/app/settings/privacy.tsx", status: "done" }],
      [3.6, { kind: "step", id: "s3", action: "read", subject: "/home/you/src/app/settings/billing.tsx", status: "done" }],
      [3.5, { kind: "step", id: "s4", action: "search", subject: "useSearchParams", status: "done", result: text("app/orders/page.tsx:12\napp/users/page.tsx:9") }],
      [2, { kind: "agent_message", id: "m3", content: text("`useSearchParams` is what the orders page does this with, so I'll do it the same way.") }],
      [1.6, { kind: "user_message", id: "m4", device: DESK, content: text("The placeholder should say “Find a setting”.") }],
      [1.2, { kind: "step", id: "s5", action: "other", subject: "Linear.get_issue", status: "done", result: text("MEH-142 Search in settings") }],
      [0.1, { kind: "step", id: "s6", action: "edit", subject: "/home/you/src/app/settings/Settings.tsx", status: "running" }],
      [0.08, { kind: "user_message", id: "q1", device: DESK, queued: true, content: text("Also make it work on a phone.") }],
      [0.05, { kind: "user_message", id: "q2", device: DESK, queued: true, content: text("The billing thread renames “Plan” to “Subscription”. Use the new name.") }],
      [0.03, { kind: "user_message", id: "q3", device: PHONE, queued: true, content: [...text("It should look like this."), shot(2)] }],
      [0.02, { kind: "user_message", id: "q4", device: null, queued: true, content: text("From another thread: tests pass.") }],
    ], now),

    goal: scene("Flaky checkout tests", [
      [40, { kind: "user_message", id: "m1", device: DESK, content: text(`/goal ${GOAL}`) }],
      [40, { kind: "goal_set", id: "m1", text: GOAL }],
      [40, { kind: "turn_started" }],
      [39, { kind: "agent_message", id: "m2", content: text("Three tests share one cart. I'll give each its own, then run the suite until it holds.") }],
      [38, { kind: "plan", items: [{ text: "Find what makes them flaky", status: "done" }, { text: "Give each test its own cart", status: "doing" }, { text: "Run the suite 20 times", status: "pending" }] }],
      [0.1, { kind: "step", id: "s1", action: "edit", subject: "/home/you/src/checkout/cart.test.ts", status: "running" }],
    ], now),
    goalQueued: scene("Flaky checkout tests", [
      [40, { kind: "user_message", id: "m1", device: DESK, content: text(`/goal ${GOAL}`) }],
      [40, { kind: "goal_set", id: "m1", text: GOAL }],
      [40, { kind: "turn_started" }],
      [39, { kind: "agent_message", id: "m2", content: text("Three tests share one cart. I'll give each its own, then run the suite until it holds.") }],
      [38, { kind: "plan", items: [{ text: "Find what makes them flaky", status: "done" }, { text: "Give each test its own cart", status: "doing" }, { text: "Run the suite 20 times", status: "pending" }] }],
      [0.1, { kind: "step", id: "s1", action: "edit", subject: "/home/you/src/checkout/cart.test.ts", status: "running" }],
      [0.05, { kind: "user_message", id: "q1", device: DESK, queued: true, content: text("Check the shipping total test too before finishing.") }],
      [0.02, { kind: "user_message", id: "q2", device: DESK, queued: true, content: text("Run the full suite once you're done.") }],
    ], now),
    goalStuck: scene("Flaky checkout tests", [
      [40, { kind: "user_message", id: "m1", device: DESK, content: text(`/goal ${GOAL}`) }],
      [40, { kind: "goal_set", id: "m1", text: GOAL }],
      [40, { kind: "turn_started" }],
      [3, { kind: "agent_message", id: "m2", content: text("Every test has its own cart now, and 41 of 42 pass each time. The last one pays through Stripe's sandbox, and there's no key for it here.") }],
      [2, { kind: "goal_stuck", id: "m1", why: "blocked", note: "Needs a Stripe test key" }],
      [2, { kind: "turn_finished", outcome: "finished", usage }],
    ], now),
    goalPaused: scene("Flaky checkout tests", [
      [40, { kind: "user_message", id: "m1", device: DESK, content: text(`/goal ${GOAL}`) }],
      [40, { kind: "goal_set", id: "m1", text: GOAL }],
      [40, { kind: "turn_started" }],
      [3, { kind: "agent_message", id: "m2", content: text("The first run passed. Next are the other 19.") }],
      [3, { kind: "goal_stuck", id: "m1", why: "paused", note: "Paused" }],
      [2, { kind: "turn_finished", outcome: "finished", usage }],
    ], now),
    goalMet: scene("Flaky checkout tests", [
      [40, { kind: "user_message", id: "m1", device: DESK, content: text(`/goal ${GOAL}`) }],
      [40, { kind: "goal_set", id: "m1", text: GOAL }],
      [40, { kind: "turn_started" }],
      [30, { kind: "goal_edited", id: "m1", text: `${GOAL}, on Linux` }],
      [3, { kind: "agent_message", id: "m2", content: text("The checkout suite holds now. Each test has its own cart, and none is skipped.") }],
      [2, { kind: "goal_over", id: "m1", end: "met", note: "20 runs in a row, 42 of 42 passed in each." }],
      [2, { kind: "turn_finished", outcome: "finished", usage }],
    ], now),

    starting: scene("Is this a bug?", [
      [2, { kind: "user_message", id: "m1", device: DESK, content: text("Is this a bug?") }],
    ] as Line[], now),
    held: {
      ...scene("Fix the burst test", [
        [32, { kind: "user_message", id: "m1", device: DESK, content: text("Why does the burst test fail now and then?") }],
        [32, { kind: "turn_started" }],
        [30, { kind: "agent_message", id: "m2", content: text("It counts refreshes before the last one is in. Waiting for all of them fixes it.") }],
        [30, { kind: "turn_finished", outcome: "finished", usage }],
        [2, { kind: "user_message", id: "m3", device: DESK, content: text("Do that, and run it a hundred times.") }],
      ] as Line[], now),
      held: { by: "away", device: "linux-02" },
    },
    permission: permission({}, now),
    permissionArtifact: permission({
      title: 'Make "How meh is doing" public',
      says: "Public Artifacts · mehusercontent.com",
      targetArtifact: "01JARTIFACT000000000000001",
    }, now),
    permissionAgain: permission({ trouble: "GitHub didn't answer, so nothing was added." }, now),
    permissionElsewhere: permission({ whereToAnswer: "Review it in the desktop app.", canReview: false }, now),
    permissionLong: permission({ title: `Add ${"Everything you could ever want ".repeat(5)}from acme/${"a-repository-with-a-long-name-".repeat(4)}?`, trouble: "GitHub didn't answer. ".repeat(8).trim() }, now),
    permissionApproved: permission({ stage: "approved", says: "You allowed this", title: "Adding Postgres", canReview: false, canDecline: false }, now),
    permissionDone: permission({ stage: "done", says: "", title: "You added Postgres from acme/tools", canReview: false, canDecline: false }, now),
    permissionDeclined: permission({ stage: "declined", says: "", title: "You didn't add Postgres", canReview: false, canDecline: false }, now),
    permissionLater: permission({ stage: "unknown", says: "Finishing", title: "Adding Postgres", canReview: false, canDecline: false }, now),
    permissionWithoutNote: {
      ...scene("Fix the slow query", permissionLines().slice(0, -1), now),
      permissions: [waitingPermission, { ...waitingPermission, id: "p2", title: "Add the connector Linear?" }],
    },
    permissionOutOfReach: withoutEvents(permission({}, now)),
    permissionForgotten: { ...scene("Fix the slow query", permissionLines(), now), permissions: [] },
    permissionOver: {
      ...scene("Fix the slow query", [
        ...permissionLines(),
        [7, { kind: "note", text: "You added Postgres from acme/tools", permission: { id: "p1", end: "done" } }],
        [6, { kind: "agent_message", id: "m3", content: text("I have its tools now, but it isn't signed in to db.example.com yet.") }],
        [6, { kind: "turn_finished", outcome: "finished", usage }],
      ], now),
      permissions: [],
    },
    awaitedSignIn: {
      ...scene("Add Fal", [
        [9, { kind: "user_message", id: "m1", device: DESK, content: text("Can you add the Fal MCP server?") }],
        [9, { kind: "turn_started" }],
        [8, { kind: "note", text: "You added Fal for meh", permission: { id: "p1", end: "done" } }],
        [7, { kind: "agent_message", id: "m2", content: text("Fal has been added. Sign in when ready and its tools will be available here.") }],
        [7, { kind: "turn_finished", outcome: "finished", usage }],
      ] as Line[], now),
      awaitedSignIns: [
        {
          id: "connector:01JCONNECTOR00000000000001",
          name: "Fal",
          title: "Sign in to Fal",
          says: "mcp.fal.ai · Only in meh",
          kind: "sign_in",
          button: "Sign in",
          inProgress: null,
          canAct: true,
          elsewhere: null,
        },
      ],
    },
    awaitedKey: {
      ...scene("Add Acme", [
        [9, { kind: "user_message", id: "m1", device: DESK, content: text("Add https://mcp.acme.dev/mcp") }],
        [9, { kind: "turn_started" }],
        [8, { kind: "note", text: "You added mcp.acme.dev for meh", permission: { id: "p1", end: "done" } }],
        [7, { kind: "turn_finished", outcome: "finished", usage }],
      ] as Line[], now),
      awaitedSignIns: [
        {
          id: "connector:01JCONNECTOR00000000000002",
          name: "acme",
          title: "Add a key for acme",
          says: "mcp.acme.dev · Only in meh",
          kind: "key",
          button: "Add a key…",
          inProgress: null,
          canAct: true,
          elsewhere: null,
        },
      ],
    },
    automationFindings: {
      ...scene("Launch", [
        [30, { kind: "user_message", id: "m1", device: DESK, content: text("Check Sentry and open PRs every hour during work hours on Haiku, and stay quiet unless something breaks.") }],
        [29, { kind: "turn_started" }],
        [28, { kind: "agent_message", id: "m2", content: text("Scheduled. I'll only surface findings when a new Sentry issue or CI failure shows up.") }],
        [28, { kind: "turn_finished", outcome: "finished", usage }],
      ] as Line[], now),
      automationFindings: [
        {
          id: "run-1",
          automationId: "auto-1",
          automationName: "Hourly Sentry & PR health check",
          threadId: "t-run-1",
          isError: false,
          statusLabel: "Reported",
          summary: "MEH-4182: IconLoader::finish panic on reconnect (14 events in the last hour).",
          atMs: now - 12 * 60_000,
          isPaused: false,
          canDismiss: true,
          canManage: true,
        },
        {
          id: "run-2",
          automationId: "auto-2",
          automationName: "CI flake monitor",
          threadId: null,
          isError: true,
          statusLabel: "Skipped (needs attention)",
          summary: "Paused: pinned profile signed out.",
          atMs: now - 45 * 60_000,
          isPaused: true,
          canDismiss: true,
          canManage: true,
        },
      ],
    },
    agentOff: {
      ...scene("Fix the burst test", [
        [32, { kind: "user_message", id: "m1", device: DESK, content: text("Why does the burst test fail now and then?") }],
        [32, { kind: "turn_started" }],
        [30, { kind: "agent_message", id: "m2", content: text("It counts refreshes before the last one is in. I'll wait for all of them.") }],
        [30, { kind: "turn_finished", outcome: "interrupted", usage }],
      ] as Line[], now),
      held: { by: "agent_off", words: "Antigravity was removed", undone_with: "Add back" },
    },
    limited: {
      ...scene("Rename the plan", [
        [1, { kind: "user_message", id: "m1", device: DESK, content: text("Rename Plan to Subscription everywhere.") }],
      ] as Line[], now),
      held: { by: "limit", device: "linux-02", most: 16, ahead: 2 },
    },
    waiting: scene("Release 2.4", [
      [32, { kind: "user_message", id: "m1", device: DESK, content: text("Open a pull request for 2.4, and merge it once the checks pass.") }],
      [32, { kind: "turn_started" }],
      [31, { kind: "step", id: "s1", action: "edit", subject: "CHANGELOG.md", status: "done", files: [{ path: "CHANGELOG.md", added: 31, removed: 2 }] }],
      [30, { kind: "step", id: "s2", action: "run", subject: "gh pr create --fill", status: "done" }],
      [29.6, { kind: "pr_changed", pr: { ...pr, state: "open", checks: "pending", status: "checks_run" }, note: "Opened pull request #482." }],
      [29.5, { kind: "waiting", id: "w0", for: { what: "checks" }, text: "checks on #482", until_ms: now + 60 * MINUTE }],
      [29.4, { kind: "agent_message", id: "m2", content: text("The pull request is open. I'll merge it when its checks pass.") }],
      [29.3, { kind: "turn_finished", outcome: "finished", usage }],
      [12, { kind: "wait_over", id: "w0", end: "happened", note: "Checks failed on #482." }],
      [12, { kind: "turn_started" }],
      [11, { kind: "step", id: "s3", action: "run", subject: "gh run rerun --failed", status: "done" }],
      [10.8, { kind: "waiting", id: "w1", for: { what: "checks" }, text: "checks on #482", until_ms: half + 60 * MINUTE }],
      [10.5, { kind: "turn_finished", outcome: "finished", usage }],
    ] as Line[], now, { pr: { ...pr, state: "open", checks: "pending", status: "checks_run" } }),

    waitingMany: scene("Release 2.4", [
      [12, { kind: "user_message", id: "m1", device: DESK, content: text("Wait for the checks, the review, the macOS build and notarization.") }],
      [12, { kind: "turn_started" }],
      [11, { kind: "pr_changed", pr: { ...pr, state: "open", checks: "pending", status: "checks_run" }, note: "Opened pull request #482." }],
      [10.9, { kind: "waiting", id: "w1", for: { what: "checks" }, text: "checks on #482", until_ms: half + 60 * MINUTE }],
      [10.8, { kind: "waiting", id: "w2", for: { what: "review" }, text: "a review of #482", until_ms: half + 120 * MINUTE, has_deadline: true }],
      [10.7, { kind: "waiting", id: "w3", for: { what: "build", of: { kind: "run", repository: "acme/api-server", run: 912 } }, text: "macOS installer", until_ms: half + 60 * MINUTE }],
      [10.6, { kind: "waiting", id: "w4", for: { what: "time" }, text: "Apple to notarize the app", until_ms: half + 30 * MINUTE, has_deadline: true }],
      [10.5, { kind: "agent_message", id: "m2", content: text("I'm waiting on the checks, a review, the macOS build, and Apple notarization.") }],
      [10.5, { kind: "turn_finished", outcome: "finished", usage }],
    ] as Line[], now, { pr: { ...pr, state: "open", checks: "pending", status: "checks_run" } }),

    background: scene("Faster test runs", [
      [9, { kind: "user_message", id: "m1", device: DESK, content: text("Run the whole test suite and tell me what fails.") }],
      [9, { kind: "turn_started" }],
      [8.5, { kind: "step", id: "s1", action: "run", subject: "./dev test", status: "done" }],
      [8.4, { kind: "background", tasks: [{ id: "b1", subject: "Run the whole test suite" }] }],
      [8.3, { kind: "agent_message", id: "m2", content: text("It's running. I'll look at what fails when it's done.") }],
      [8.2, { kind: "turn_finished", outcome: "finished", usage }],
    ] as Line[], now),

    looked: scene("Steps on one level", [
      [6, { kind: "user_message", id: "m1", device: DESK, content: text("See how others do this. Some cleanup may make it easier to use.") }],
      [6, { kind: "turn_started" }],
      [5.9, { kind: "agent_message", id: "m2", content: text("Now the current look in a long turn, and how others handle this.") }],
      ...ran(5.8, 0.7, { id: "s1", action: "run", subject: BUILD_AND_SHOOT }),
      ...["Codex app \"Worked for\" collapsed activity tool calls grouped \"Explored\" \"Ran\" commands", "Claude Code desktop transcript view mode Normal Verbose Summary tool calls collapsed"].flatMap((subject, i) => ran(5, 0.1, { id: `q${i}`, action: "search", subject, result: text("8 results") })),
      ...["opened", "steps", "running"].flatMap((name, i) => ran(4.8, 0.01, { id: `p${i}`, action: "read", subject: `/tmp/shots/${name}-1000.png`, result: [shot(i)] })),
      ...ran(4.7, 0.02, { id: "s2", action: "run", subject: "sed -n 1,95p src/style.css; sed -n 126,175p src/style.css; sed -n 283,312p src/style.css; grep -n \"opens\" src/look.css", status: "failed" }),
      [4.6, { kind: "step", id: "h", action: "other", subject: "How agent apps fold work", status: "running" }],
      ...["forum.example.com/t/always-expand-the-activity-and-tool-logs/1400676", "forum.example.com/t/tool-calls-outside-the-worked-for-section/1399987", "code.example.com/docs/en/desktop"].flatMap((page, i) => ran(4.5, 0.05, { id: `w${i}`, helper: "h", action: "read", subject: `https://${page}`, result: text("403"), ...(i < 2 && { status: "failed" }) })),
      [4.3, { kind: "step", id: "h", action: "other", subject: "How agent apps fold work", status: "done", result: text("They nest it twice, and people complain.") }],
      [4, { kind: "agent_message", id: "m3", content: text("The page takes back a scroll that it hasn't heard of yet. I'll prove that with a test first.") }],
      ...ran(3.9, 0.01, { id: "e0", action: "read", subject: "src/scroll.ts", result: text("export class Scroll {") }),
      ...ran(3.8, 0.01, { id: "e1", action: "edit", subject: "test/browser/away.test.ts", files: [{ path: "test/browser/away.test.ts", added: 17, removed: 0 }] }),
      ...ran(3.7, 0.3, { id: "t1", action: "run", subject: "node --test test/browser/away.test.ts", about: "Run the tests for scrolling away", status: "failed", brief: { exit_code: 1, tests: { passed: 3, failed: 1 } } }),
      ...ran(3.2, 0.01, { id: "e2", action: "edit", subject: "src/scroll.ts", files: [{ path: "src/scroll.ts", added: 3, removed: 1 }] }),
      ...ran(3, 0.2, { id: "t2", action: "run", subject: "node --test test/browser/away.test.ts", about: "Run the tests for scrolling away", brief: { tests: { passed: 4, failed: 0 } } }),
      ...ran(2.5, 0.01, { id: "p9", action: "read", subject: "/tmp/shots/long-1000.png", result: [shot(3)] }),
      [2, { kind: "subthread_started", thread: ANALYSIS, title: "Review: scrolls the page hasn't heard of" }],
      [1.5, { kind: "compacted" }],
      [0.6, { kind: "step", id: "c", action: "run", subject: "./dev test --staged && git commit -F message", about: "Test and commit what is staged", status: "running" }],
    ] as Line[], now),

    helpers: scene("Go through the issues", [
      [4, { kind: "user_message", id: "m1", device: DESK, content: text("Go through the open issues, and split them up.") }],
      [4, { kind: "turn_started" }],
      ...["#11 to #207", "#213 to #320", "#322 to #378"].map((which, i): Line => [3.6, { kind: "step", id: `a${i}`, action: "other", subject: `Garden issues ${which}`, status: "running" }]),
      [3.5, { kind: "background", tasks: ["#11 to #207", "#213 to #320", "#322 to #378"].map((which, i) => ({ id: `t${i}`, subject: `Garden issues ${which}`, helper: `a${i}` })) }],
      [3.4, { kind: "step", id: "h1", helper: "a0", action: "read", subject: "crates/meh-app/src/terminal.rs", status: "running" }],
      [3.4, { kind: "step", id: "h1", helper: "a0", action: "read", subject: "crates/meh-app/src/terminal.rs", status: "done" }],
      [3, { kind: "step", id: "h2", helper: "a0", action: "read", subject: ".agents/skills/garden-github/SKILL.md", status: "running" }],
      [3, { kind: "step", id: "h2", helper: "a0", action: "read", subject: ".agents/skills/garden-github/SKILL.md", status: "done" }],
      [2.5, { kind: "step", id: "h3", helper: "a0", action: "run", subject: "jq 'sort_by(.number)' open.json", status: "running" }],
      [2.4, { kind: "step", id: "h3", helper: "a0", action: "run", subject: "jq 'sort_by(.number)' open.json", status: "done" }],
      [2, { kind: "step", id: "h4", helper: "a0", action: "search", subject: "offline queue", status: "running" }],
      [2, { kind: "step", id: "h4", helper: "a0", action: "search", subject: "offline queue", status: "done" }],
      [1, { kind: "step", id: "g1", helper: "a1", action: "other", subject: "github.list_issues", status: "running" }],
      [0.9, { kind: "step", id: "g1", helper: "a1", action: "other", subject: "github.list_issues", status: "failed" }],
      [0.1, { kind: "step", id: "h5", helper: "a0", action: "run", subject: "git log --grep='#142' origin/main", status: "running" }],
    ] as Line[], now),

    workflow: { ...scene("Confirmed bugs in nine groups", [
      [70, { kind: "user_message", id: "m1", device: DESK, content: text("Let's do it.") }],
      [70, { kind: "turn_started" }],
      [69, { kind: "step", id: "s1", action: "run", subject: "git log --oneline origin/main", status: "done" }],
      [67, { kind: "background", tasks: [{ id: "w1", subject: "Fix 26 confirmed bugs in 9 groups, each in its own worktree with a test, then have each group reviewed on another model" }] }],
      [64, { kind: "agent_message", id: "m2", content: text("The fixes are under way. I'll look through what comes back.") }],
      [64, { kind: "turn_finished", outcome: "finished", usage }],
    ] as Line[], now), workflow: { task: "w1", progress: workflowAt(now) } },

    backgroundLong: scene("Docs for threads", [
      [9, { kind: "user_message", id: "m1", device: DESK, content: text("Push it, and check that the docs are live.") }],
      [9, { kind: "turn_started" }],
      [8.4, { kind: "background", tasks: [{ id: "b1", subject: DOCS_ARE_LIVE }] }],
      [8.3, { kind: "agent_message", id: "m2", content: text("It's pushed. I'll say when the page is there.") }],
      [8.2, { kind: "turn_finished", outcome: "finished", usage }],
    ] as Line[], now),

    backgroundBeside: scene("Faster test runs", [
      [9, { kind: "user_message", id: "m1", device: DESK, content: text("Run the whole test suite, and look at why it's slow meanwhile.") }],
      [9, { kind: "turn_started" }],
      [8.5, { kind: "step", id: "s1", action: "run", subject: "./dev test", status: "done" }],
      [8.4, { kind: "background", tasks: [{ id: "b1", subject: "Run the whole test suite" }] }],
      [8.3, { kind: "agent_message", id: "m2", content: text("It's running. Meanwhile I'll look at what takes longest.") }],
      [0.6, { kind: "background", tasks: [{ id: "b1", subject: "Run the whole test suite" }, { id: "b2", subject: "Time every test in crates/mehd, one at a time, and sort them by how long they took" }] }],
      [0.5, { kind: "step", id: "s2", action: "read", subject: "scripts/checks.mjs", status: "running" }],
    ] as Line[], now),

    pages: scene("Write the docs", [
      [40, { kind: "user_message", id: "m1", device: DESK, content: text("Let me see them.") }],
      [40, { kind: "turn_started" }],
      [38, { kind: "shown", by: "preview", content: [{ type: "resource_link", uri: "http://localhost:5173/docs/", name: "Docs" }] }],
      [37, { kind: "shown", by: "preview", content: [{ type: "resource_link", uri: "http://localhost:5174/", name: "http://localhost:5174/" }] }],
      [35, { kind: "agent_message", id: "m2", content: text("Both are up.") }],
      [35, { kind: "turn_finished", outcome: "finished", usage }],
    ] as Line[], now),

    cards: scene("Everything shown as a card", [
      [60, { kind: "user_message", id: "m1", device: DESK, content: [...text("Here's the log and a picture from staging. Write up what you found."), file("staging-export.zip", 4_400_000)] }],
      [60, { kind: "turn_started" }],
      [59, { kind: "agent_message", id: "a1", content: text("The spec is ready to read.") }],
      [58, { kind: "shown", by: "show", content: [{ type: "resource", uri: "meh://shown/connector-servers-spec.md", mime: "text/markdown", data: { text: SPEC_MD } }] }],
      [57, { kind: "agent_message", id: "a2", content: text("The numbers behind it, and the log they come from.") }],
      [56, { kind: "shown", by: "show", content: [
        { type: "resource", uri: "file:///repo/bench.csv", mime: "text/csv", data: { text: "host,p50 ms,p99 ms,build\natlas,1.02,1.31,0.5.0\nbuild-02,1.04,1.90,0.5.0\nlinux-02,1.10,1.44,0.4.9\n" } },
        { type: "resource", uri: "file:///repo/refresh.log", mime: "text/plain", data: { blob: { id: "blob-log", bytes: 38_000 } } },
        { type: "resource", uri: "file:///repo/refresh.diff", mime: "text/x-diff", data: { text: "@@ -41,2 +41,2 @@\n-let tok = fetch_new(account).await?;\n+let tok = self.inflight.get_or_spawn(key).await?;\n tok.save(&store)\n" } },
      ] }],
      [55, { kind: "shown", by: "show", content: [chart("Median by burst size", { type: "bar", labels: ["1", "8", "16", "32", "64"], series: [{ name: "Before", values: [1.1, 4.2, 9.8, 21, 43] }, { name: "After", values: [1.0, 1.1, 1.1, 1.2, 1.4] }] })] }],
      [54, { kind: "shown", by: "show", content: [page("One refresh for a burst", DIAGRAM)] }],
      [53, { kind: "shown", by: "show", content: [model("pawn.glb", { blob: { id: "blob-pawn", bytes: 44_040 } })] }],
      [52, { kind: "agent_message", id: "a3", content: text("This is the change itself:\n\n```rust src/auth/refresh.rs\nlet tok = self.inflight.get_or_spawn(key).await?;\ntok.save(&store)\n```\n\nAnd the rest, to open when you need it.") }],
      [51, { kind: "shown", by: "show", content: [
        { type: "resource", uri: "meh://shown/voiceover.wav", mime: "audio/wav", data: { blob: { id: "audio-demo-theme", bytes: 480_000, text: false } } },
        { type: "resource", uri: "file:///repo/build.tar.gz", mime: "application/gzip", data: { blob: { id: "blob-layers", bytes: 60_000_000, text: false } } },
        { type: "resource_link", uri: "https://example.com/report.pdf", name: "Load test report", mime: "application/pdf" },
      ] }],
      [50, { kind: "shown", by: "artifact", content: [{ type: "resource_link", uri: "meh://artifact/01ARTPROPOSAL0000000000001", name: "Connector map", mime: "Updated · v4 · Rework the sign-in step" }] }],
      [49, { kind: "shown", by: "bench-tools", content: [app(BENCH_APP)] }],
      [48, { kind: "turn_finished", outcome: "finished", usage }],
    ] as Line[], now),
    artifacts: scene("Wide-Event Store proposal", [
      [40, { kind: "user_message", id: "m1", device: DESK, content: text("Draft the interactive proposal artifact and polish the layout.") }],
      [40, { kind: "turn_started" }],
      [39, { kind: "shown", by: "artifact", content: [{ type: "resource_link", uri: "meh://artifact/01ARTPROPOSAL0000000000001", name: "Wide-Event Store for Agents (Proposal v13)", mime: "Created · Space Artifact · v1" }] }],
      [38, { kind: "shown", by: "artifact", content: [{ type: "resource_link", uri: "meh://artifact/01ARTPROPOSAL0000000000001", name: "Wide-Event Store for Agents (Proposal v13)", mime: "Updated · v2 · Upgrade to presentation-ready illustrated narrative covering architecture, SVG diagrams, scale distributions, interactive economics, competitive landscape, trade-offs, and validation gate" }] }],
      [37, { kind: "shown", by: "artifact", content: [{ type: "resource_link", uri: "meh://artifact/01ARTPROPOSAL0000000000001", name: "Wide-Event Store for Agents (Proposal v13)", mime: "Updated · v3 · Fix mobile grid horizontal overflow, align $0.0111/M rounding, and polish Figure 1 and Figure 4 labels" }] }],
      [36, { kind: "shown", by: "artifact", content: [{ type: "resource_link", uri: "meh://artifact/01ARTPROPOSAL0000000000001", name: "Wide-Event Store for Agents (Proposal v13)", mime: "Opened · Space Artifact · v3" }] }],
      [35, { kind: "agent_message", id: "m2", content: text("Let me know if you want to adjust the framing, tone, or any section before sharing it.") }],
      [35, { kind: "turn_finished", outcome: "finished", usage }],
      [20, { kind: "user_message", id: "m3", device: DESK, content: text("Tighten the economics section and add a rollout checklist artifact.") }],
      [20, { kind: "turn_started" }],
      [19, { kind: "shown", by: "artifact", content: [{ type: "resource_link", uri: "meh://artifact/01ARTPROPOSAL0000000000001", name: "Wide-Event Store for Agents (Proposal v13)", mime: "Updated · v4 · Rework cost curves" }] }],
      [18, { kind: "shown", by: "artifact", content: [{ type: "resource_link", uri: "meh://artifact/01ARTPROPOSAL0000000000001", name: "Wide-Event Store for Agents (Proposal v13)", mime: "Updated · v5 · Upgrade to presentation-ready illustrated narrative covering architecture, SVG diagrams, scale distributions, interactive economics, competitive landscape, trade-offs, and validation gate across desktop and narrow viewports" }] }],
      [17, { kind: "shown", by: "artifact", content: [{ type: "resource_link", uri: "meh://artifact/01ARTPROPOSAL0000000000001", name: "Wide-Event Store for Agents (Proposal v13)", mime: "Opened · Space Artifact · v5" }] }],
      [16, { kind: "shown", by: "artifact", content: [{ type: "resource_link", uri: "meh://artifact/01ARTCHECKLIST000000000002", name: "Wide-Event Store Production Rollout, Backfill Verification, and Canary Cutover Checklist", mime: "Created · Project Artifact · v1" }] }],
      [15, { kind: "agent_message", id: "m4", content: text("Updated the proposal economics and created the rollout checklist.") }],
      [15, { kind: "turn_finished", outcome: "finished", usage }],
    ] as Line[], now),

    models: scene("Pieces for the chess page", [
      [9, { kind: "user_message", id: "u1", device: DESK, content: text("Make a pawn for the chess page, and one that jumps when it can move.") }],
      [9, { kind: "turn_started" }],
      [4, { kind: "shown", by: "show", content: [model("pawn.glb", { blob: { id: "blob-pawn", bytes: 44_040 } })] }],
      [3, { kind: "shown", by: "show", content: [model("pawn-jumping.glb", { blob: { id: "blob-pawn-jumping", bytes: 44_452 } })] }],
      [2, { kind: "agent_message", id: "a1", content: text("Both are in `assets/`. Press one to turn it.") }],
      [2, { kind: "turn_finished", outcome: "finished", usage }],
    ], now),
    video: scene("Telescope Simulator Trailer v2", [
      [9, { kind: "user_message", id: "u1", device: DESK, content: text("Render the 30s trailer at 1080p60 and show it here.") }],
      [9, { kind: "turn_started" }],
      [4, { kind: "shown", by: "show", content: [{
        type: "resource",
        uri: "meh://shown/telescope_trailer_30s.mp4",
        mime: "video/mp4",
        data: { blob: { id: "video-trailer", bytes: 32_000_000, text: false } },
      }] }],
      [2, { kind: "agent_message", id: "a1", content: text("Trailer v2 is rendered at 1080p60. Press play to watch inline, or open it in the side panel.") }],
      [2, { kind: "turn_finished", outcome: "finished", usage }],
    ], now),
    audio: scene("Voiceover and synth render", [
      [9, { kind: "user_message", id: "u1", device: DESK, content: text("Render the trailer synth stem and voiceover clip.") }],
      [9, { kind: "turn_started" }],
      [4, { kind: "shown", by: "show", content: [{
        type: "resource",
        uri: "meh://shown/theme_song.wav",
        mime: "audio/wav",
        data: { blob: { id: "audio-demo-theme", bytes: 4_800_000, text: false } },
      }] }],
      [3, { kind: "shown", by: "show", content: [{
        type: "audio",
        mime: "audio/wav",
        data: { blob: { id: "audio-demo-voice", bytes: 24_044, text: false } },
      }] }],
      [2, { kind: "agent_message", id: "a1", content: text("Both audio stems are ready. Press play inline or open one in the side panel.") }],
      [2, { kind: "turn_finished", outcome: "finished", usage }],
    ], now),
    board: scene("Sensor hub board", [
      [9, { kind: "user_message", id: "u1", device: DESK, content: text("Route the sensor hub on two layers and show me.") }],
      [9, { kind: "turn_started" }],
      [4, { kind: "shown", by: "kicad", content: [board("sensor-hub.kicad_pcb", { knowsCards: true, preview: BOARD_STILL })] }],
      [3, { kind: "shown", by: "kicad", content: [{
        type: "resource",
        uri: "board://7/parts.csv",
        mime: "text/csv",
        data: { text: "Part,Count,Price\nRP2350,1,0.80\nPin header,22,0.04\nUSB-C,1,0.31\n" },
        card: { name: "Parts for the hub", original: { mime: "application/octet-stream", data: { blob: { id: "blob-layers", bytes: 5_000 } } } },
      }] }],
      [2, { kind: "agent_message", id: "a1", content: text("It's routed on two layers, with no errors in the design check. The ground plane is on the back.") }],
      [2, { kind: "turn_finished", outcome: "finished", usage }],
    ], now),
    boards: scene("Three ways to show a board", [
      [4, { kind: "shown", by: "kicad", content: [board("standard.kicad_pcb", { knowsCards: false, preview: BOARD_STILL })] }],
      [3, { kind: "shown", by: "kicad", content: [board("no-preview.kicad_pcb", { knowsCards: true })] }],
      [2, { kind: "shown", by: "blender", content: [{ ...model("pawn.glb", { base64: pawn() }), card: { name: "pawn.blend", preview: { mime: "image/svg+xml", data: { base64: btoa(boardStill) } } } }] }],
    ], now),
    brokenModel: scene("A piece that broke", [
      [2, { kind: "shown", by: "show", content: [model("pawn.glb", { base64: "AAAA" })] }],
    ], now),
    gallery: scene("New settings page", [
      [40, { kind: "user_message", id: "m1", device: DESK, content: [...text("Make it look like this one."), shot(1)] }],
      [40, { kind: "turn_started" }],
      [38, { kind: "step", id: "s1", action: "edit", subject: "app/settings/page.tsx", status: "done", files: [{ path: "app/settings/page.tsx", added: 122, removed: 87 }] }],
      [36, { kind: "shown", by: "preview", content: [shot(0)] }],
      [35, { kind: "agent_message", id: "m2", content: text("The page is on the new layout.") }],
      [35, { kind: "turn_finished", outcome: "finished", usage }],
      [30, { kind: "user_message", id: "m3", device: DESK, content: text("How is it on a phone and a tablet?") }],
      [30, { kind: "turn_started" }],
      [29, { kind: "shown", by: "preview", content: [shot(0), shot(2), shot(4)] }],
      [28, { kind: "agent_message", id: "m4", content: text("It fits both. The list moves above the form when there's no room beside it.") }],
      [28, { kind: "turn_finished", outcome: "finished", usage }],
      [20, { kind: "user_message", id: "m5", device: DESK, content: text("Show me every page, please.") }],
      [20, { kind: "turn_started" }],
      ...SCREENS.map((_, i): Line => [19 - i, { kind: "shown", by: "preview", content: [shot(i)] }]),
      [10, { kind: "replied", id: "r1", content: text("These are all eight. **Billing** still has the old buttons, and I left it alone because another thread is on it.") }],
      [9.8, { kind: "turn_finished", outcome: "finished", usage }],
    ], now),

    cleared: scene("Tidy up the settings", [
      [60 * DAY, { kind: "user_message", id: "m1", device: DESK, content: [...text("Make the list look like this."), gone(1)] }],
      [60 * DAY, { kind: "turn_started" }],
      [60 * DAY, cleared("s1", "npm run check")],
      [60 * DAY, { kind: "step", id: "s2", action: "run", subject: "mkdir -p shots", status: "done" }],
      [60 * DAY, cleared("s3", "npm test", { status: "failed", brief: { exit_code: 1, tests: { passed: 40, failed: 2 }, is_gone: true } })],
      [60 * DAY, cleared("s4", LONG_COMMAND, { brief: { is_gone: true, is_cut: true } })],
      [60 * DAY, cleared("s5", "rows in app/settings", { action: "search" })],
      [60 * DAY, { kind: "step", id: "s6", action: "edit", subject: "app/settings/list.tsx", status: "done", files: [{ path: "app/settings/list.tsx", added: 22, removed: 7 }], result: text(""), brief: { is_gone: true } }],
      [60 * DAY, { kind: "shown", by: "show", content: [gone(0)] }],
      [60 * DAY, { kind: "agent_message", id: "m2", content: text("The list has the new layout.") }],
      [60 * DAY, { kind: "turn_finished", outcome: "finished", usage }],
      [59 * DAY, { kind: "user_message", id: "m3", device: DESK, content: text("Show me every page.") }],
      [59 * DAY, { kind: "turn_started" }],
      ...[2, 3, 4, 5].map((i): Line => [59 * DAY, { kind: "shown", by: "preview", content: [gone(i)] }]),
      [59 * DAY, { kind: "shown", by: "show", content: [{ type: "resource", uri: "meh://shown/One refresh for a burst", mime: "text/html", data: { blob: { id: "cleared-page", bytes: 90_000, text: true } } }] }],
      [59 * DAY, { kind: "screen_used", by: "meh:browser", id: "old", title: "To-dos", about: "localhost:3000", content: [gone(6)] }],
      [59 * DAY, { kind: "agent_message", id: "m4", content: text("These are all of them.") }],
      [59 * DAY, { kind: "turn_finished", outcome: "finished", usage }],
      [58 * DAY, { kind: "archived", why: "by_hand" }],
      [6, { kind: "restored" }],
      [5, { kind: "user_message", id: "m5", device: DESK, content: text("Does it still pass?") }],
      [5, { kind: "turn_started" }],
      [4, { kind: "step", id: "s7", action: "run", subject: "npm run check", status: "done", result: text("Checked 214 files in 3.1s. No errors.") }],
      [4, { kind: "shown", by: "show", content: [shot(0)] }],
      [4, { kind: "agent_message", id: "m6", content: text("It does.") }],
      [4, { kind: "turn_finished", outcome: "finished", usage }],
    ] as Line[], now),

    expired: scene("Compare the exports", [
      [60 * DAY, { kind: "user_message", id: "m1", device: DESK, content: [
        ...text("Make the list look like this. The numbers are in the report."),
        shot(1),
        { type: "resource", uri: "file:///pasted.txt", mime: "text/plain", data: { text: "week,exports\n48,1204\n49,1377\n" } },
        { type: "resource", uri: "file:///report.pdf", mime: "application/pdf", data: { blob: { id: "plain-report", bytes: 2_400_000 } } },
        { type: "resource", uri: "file:///rows.csv", mime: "text/csv", data: { text: "week,exports\n48,1204\n" } },
        file("recording.mov", 310_000_000),
      ] }],
      [60 * DAY, { kind: "turn_started" }],
      [60 * DAY, cleared("s1", "npm run check")],
      [60 * DAY, { kind: "shown", by: "show", content: [chart("Exports by week", { type: "bar", labels: ["48", "49"], series: [{ name: "Exports", values: [1204, 1377] }] })] }],
      [60 * DAY, { kind: "shown", by: "show", content: [{ type: "resource_link", uri: "https://example.com/exports", name: "Exports" }] }],
      [60 * DAY, { kind: "shown", by: "preview", content: [shot(2), shot(3)] }],
      [60 * DAY, { kind: "agent_message", id: "m2", content: text("The list has the new layout, and exports went up by 14% in a week.") }],
      [60 * DAY, { kind: "turn_finished", outcome: "finished", usage }],
      [59 * DAY, { kind: "archived", why: "merged" }],
      [29 * DAY, { kind: "expired" }],
    ] as Line[], now),

    partlyCleared: scene("Some went, some stay", [
      [40, { kind: "user_message", id: "m1", device: DESK, content: text("Show me every page.") }],
      [40, { kind: "turn_started" }],
      [39, { kind: "shown", by: "preview", content: [gone(0), gone(1), gone(2), gone(3), gone(4), shot(5), shot(6)] }],
      [38, { kind: "turn_finished", outcome: "finished", usage }],
    ], now),

    offline: scene("On a device that's off", [
      [40, { kind: "user_message", id: "m1", device: DESK, content: [...text("Make the list look like this."), gone(1, "away")] }],
      [40, { kind: "turn_started" }],
      [39, { kind: "step", id: "s1", action: "run", subject: "npm run check", status: "done", result: text("Checked 214 files in 3.1s. No errors.") }],
      [38, { kind: "shown", by: "show", content: [gone(0, "away")] }],
      [37, { kind: "shown", by: "show", content: [{ type: "resource", uri: "meh://shown/One refresh for a burst", mime: "text/html", data: { blob: { id: "away-page", bytes: 90_000, text: true } } }] }],
      [36, { kind: "agent_message", id: "m2", content: text("The list has the new layout.") }],
      [36, { kind: "turn_finished", outcome: "finished", usage }],
    ], now),

    noPreview: scene("Pictures too big for a preview", [
      [40, { kind: "user_message", id: "m1", device: DESK, content: text("Render the product photos for the spring page.") }],
      [39, { kind: "turn_started" }],
      [39, { kind: "shown", by: "preview", content: [gone(0, "plain"), gone(1, "plain")] }],
      [38, { kind: "shown", by: "show", content: [gone(2, "plain")] }],
      [38, { kind: "turn_finished", outcome: "finished", usage }],
    ], now),
    severalOffline: scene("Pictures on a device that's off", [
      [40, { kind: "user_message", id: "m1", device: DESK, content: text("Show me every page.") }],
      [40, { kind: "turn_started" }],
      [39, { kind: "shown", by: "preview", content: [0, 1, 2, 3, 4, 5, 6].map((i) => gone(i, "away")) }],
      [38, { kind: "turn_finished", outcome: "finished", usage }],
    ], now),

    screens: { ...scene("Swipe to finish a to-do", [
      [40, { kind: "user_message", id: "m1", device: DESK, content: text("Let people swipe to finish one.") }],
      [40, { kind: "turn_started" }],
      [39, { kind: "step", id: "s1", action: "edit", subject: "App/ListView.swift", status: "done", files: [{ path: "App/ListView.swift", added: 22, removed: 7 }] }],
      [38, { kind: "screen_used", by: "meh:ios-simulator", id: "phone", title: "iPhone 18 Pro", about: "iOS 27.3", content: [shot(4)] }],
      [38, { kind: "step", id: "s2", action: "other", subject: "take_screenshot", status: "done", result: [shot(0), shot(2)] }],
      [37, { kind: "screen_used", by: "meh:browser", id: "old", title: "Swipe actions, explained", about: "example.com/a/rather/long/address/that/does/not/fit", content: [shot(2)] }],
      [36, { kind: "screen_used", by: "meh:browser", id: "page", title: "To-dos", about: "localhost:3000", content: [shot(0)] }],
      [35, { kind: "screen_used", by: "meh:ios-simulator", id: "phone", title: "iPhone 18 Pro", about: "iOS 27.3", content: [shot(4)] }],
      [35, { kind: "agent_message", id: "m2", content: text("Swiping right finishes a to-do now. I tried it in the simulator and on the web page.") }],
      [35, { kind: "turn_finished", outcome: "finished", usage }],
    ], now), open: [{ by: "meh:ios-simulator", id: "phone" }, { by: "meh:browser", id: "page" }] },

    shownPages: scene("Pages an agent made", [
      [9, { kind: "user_message", id: "m1", device: DESK, content: text("How does a burst get to one refresh? Draw it.") }],
      [9, { kind: "turn_started" }],
      [8, { kind: "shown", by: "show", content: [page("One refresh for a burst", DIAGRAM)] }],
      [7, { kind: "agent_message", id: "m2", content: text("Only the first request asks. The others wait for its answer.") }],
      [6, { kind: "turn_finished", outcome: "finished", usage }],
    ], now),

    asksAboutPage: scene("Fix the New thread page", [
      [9, { kind: "user_message", id: "m1", device: DESK, content: text("The New thread page looks off on a closed Duo.") }],
      [9, { kind: "turn_started" }],
      [8, { kind: "agent_message", id: "m2", content: text("This is where it goes wrong.") }],
      [8, { kind: "shown", by: "show", content: [page("Where it jumps", WIDGET)] }],
      [7, { kind: "agent_message", id: "m3", content: text("I drew three designs. You can switch between them.") }],
      [6, { kind: "shown", by: "show", content: [page("New thread, closed Duo", MOCKS)] }],
      [6, { kind: "agent_message", id: "m4", content: text("I'd build C. Nothing is built yet.") }],
      [5, { kind: "asked", id: "q1", question: "Which one should I build?", choices: ["A. One row of controls", "B. Controls down the side", "C. The page is the box"], pick: 2 }],
    ], now),

    tallPage: scene("A page that wants the whole window", [
      [9, { kind: "user_message", id: "m1", device: DESK, content: text("Show me.") }],
      [9, { kind: "turn_started" }],
      [8, { kind: "shown", by: "show", content: [page("Tall", `<body style="min-height:100vh;padding:20px">As tall as its window, and more.`)] }],
      [7, { kind: "turn_finished", outcome: "finished", usage }],
    ], now),

    failure: scene("Move the build to Bun", [
      [9, { kind: "user_message", id: "m1", device: DESK, content: text("Move the build from npm to Bun.") }],
      [9, { kind: "turn_started" }],
      [8.6, { kind: "agent_message", id: "m2", content: text("I'll start with the lockfile and see what the tests say.") }],
      [8, { kind: "step", id: "s1", action: "run", subject: "bun install", status: "done", result: text("312 packages installed [4.21s]") }],
      [6, { kind: "step", id: "s2", action: "run", subject: "bun test", status: "failed", brief: { exit_code: 1 }, result: text(`Exit code 1\n${Array.from({ length: 60 }, (_, i) => `test/settings_${i}.test.ts: ok`).join("\n")}\ntest/build.test.ts: Cannot find module "sharp"`) }],
      [5, { kind: "turn_finished", outcome: "failed", error: "Claude ran out of memory and stopped. Send a message to go on.", usage }],
    ], now),

    long: long(now),

    folded: scene("Check the Windows build", [
      [9, { kind: "user_message", id: "m1", device: DESK, content: text("Does the second build work on Windows?") }],
      [9, { kind: "turn_started" }],
      [2, { kind: "agent_message", id: "m2", content: text(FOLDED) }],
      [1, { kind: "turn_finished", outcome: "finished", usage }],
    ], now),

    replies: scene("Coalesce token refresh requests", [
      [14, { kind: "user_message", id: "m1", device: DESK, content: text("Concurrent requests all refresh the OAuth token at once. Can we coalesce them?") }],
      [14, { kind: "turn_started" }],
      [12, { kind: "agent_message", id: "m2", content: text("I coalesced concurrent refreshes behind a shared watch channel.\n\nIf a refresh is already in flight, callers await the active handle instead of firing a second token request. On timeout, each waiter falls back to a fresh attempt.") }],
      [12, { kind: "turn_finished", outcome: "finished", usage }],
      [10, {
        kind: "user_message",
        id: "m3",
        device: DESK,
        content: text("Wait — shouldn't a timed-out waiter share the next retry instead of starting its own?"),
        reply_to: {
          to: { is: "message", id: "m2", seq: 4 },
          part: { is: "selection" },
          excerpt: "On timeout, each waiter falls back to a fresh attempt.",
        },
      }],
      [10, { kind: "turn_started" }],
      [8, { kind: "agent_message", id: "m4", content: text("Good catch — if 30 waiters time out together, they'd stampede again. I'll reset the shared slot on timeout so only the first waiter starts the retry and the rest attach to it.") }],
      [8, { kind: "turn_finished", outcome: "finished", usage }],
      [4, {
        kind: "user_message",
        id: "m5",
        device: DESK,
        content: text("Looks great, go ahead and add a test for that."),
        reply_to: {
          to: { is: "message", id: "m4", seq: 8 },
          excerpt: "Good catch — if 30 waiters time out together, they'd stampede again. I'll reset the shared slot on timeout so only the first waiter starts the retry and the rest attach to it.",
        },
      }],
      [4, { kind: "turn_started" }],
      [3, { kind: "step", id: "s1", action: "run", subject: "cargo test refresh_timeout", status: "running" }],
      [1, {
        kind: "user_message",
        id: "m6",
        device: DESK,
        queued: true,
        content: text("Also check whether we cancel the old request on drop."),
        reply_to: {
          to: { is: "message", id: "m2", seq: 4 },
          excerpt: "I coalesced concurrent refreshes behind a shared watch channel.",
        },
      }],
    ], now),
    hostile: scene("<img src=x onerror=pwned()> <script>pwned()</script>", [
      [9, { kind: "user_message", id: "m1", device: DESK, content: text(HOSTILE_MARKDOWN) }],
      [9, { kind: "turn_started" }],
      [8, { kind: "agent_message", id: "m2", content: text(HOSTILE_MARKDOWN) }],
      [7, { kind: "step", id: "s1", action: "run", subject: "<img src=x onerror=pwned()>", status: "done", result: [...text(HOSTILE_MARKDOWN), app(HOSTILE_APP, ["https://ok.example.com", "*", "https://evil.example; script-src *", "'unsafe-eval'", "data:"])] }],
      [6, { kind: "shown", by: "<b onmouseover=pwned()>show</b>", content: [
        { type: "image", mime: "image/svg+xml", data: { text: `<svg xmlns="http://www.w3.org/2000/svg" width="80" height="40" onload="top.pwned()"><script>top.pwned()</script><rect width="80" height="40" fill="#888"/></svg>` }, name: "\"><script>pwned()</script>.svg" },
        { type: "resource_link", uri: "javascript:pwned()", name: "Totally a report" },
        { type: "resource", uri: "ui://x/page.html", mime: "text/html", data: { text: HOSTILE_APP } },
      ] }],
      [5, { kind: "note", text: "<img src=x onerror=pwned()> [x](javascript:pwned())" }],
      [4, { kind: "asked", id: "q1", question: HOSTILE_MARKDOWN, choices: ["<img src=x onerror=pwned()>", "[ok](https://example.com)"], pick: 1 }],
    ], now),
    mermaidKinds: scene("Kinds of Mermaid diagrams", [
      [2, { kind: "user_message", id: "m1", device: DESK, content: text("Draw one of each") }],
      [2, { kind: "turn_started" }],
      [1, { kind: "agent_message", id: "m2", content: text(MERMAID_KINDS.map((source) => `\`\`\`mermaid\n${source}\n\`\`\``).join("\n\n")) }],
      [1, { kind: "turn_finished", outcome: "finished", usage }],
    ], now),
    mermaid: scene("Mermaid diagrams", [
      [12, { kind: "user_message", id: "m1", device: DESK, content: text("Here is the state machine:\n\n```mermaid\nstateDiagram-v2\n  [*] --> Idle\n  Idle --> Running\n  Running --> [*]\n```\n\nCan you expand the auth flow?") }],
      [12, { kind: "turn_started" }],
      [10, {
        kind: "agent_message",
        id: "m2",
        content: text([
          "Here are the diagrams:",
          "",
          "```mermaid",
          "flowchart LR",
          "  A[Agent] -->|mehd mcp sentry| M[mehd on the device]",
          "  A -->|mehd mcp dibs| M",
          "  A -->|mehd mcp playwright| M",
          "  M -->|/mcp, for this thread| G[Gateway: keys and checks]",
          "  G --> S[Sentry]",
          "  G --> D[dibs]",
          "  M -->|runs it here| P[Playwright]",
          "```",
          "",
          "```mermaid title=\"Auth flow\"",
          "graph TD",
          "  A[Client] -->|Token| B{Gateway}",
          "  B -->|Valid| C[Worker]",
          "  B -->|Expired| D[Refresh]",
          "```",
          "",
          "```mermaid",
          "sequenceDiagram",
          "  User->>App: Open thread",
          "  App->>Gateway: Fetch turns",
          "  Gateway-->>App: Events",
          "```",
          "",
          "```mermaid title=\"Wide pipeline\"",
          "graph LR",
          "  S1[Ingest] --> S2[Validate] --> S3[Enrich] --> S4[Partition] --> S5[Transform] --> S6[Aggregate] --> S7[Publish] --> S8[Archive]",
          "```",
          "",
          "```mermaid title=\"Tall flow\"",
          "graph TD",
          "  N1[Step 1] --> N2[Step 2]",
          "  N2 --> N3[Step 3]",
          "  N3 --> N4[Step 4]",
          "  N4 --> N5[Step 5]",
          "  N5 --> N6[Step 6]",
          "  N6 --> N7[Step 7]",
          "  N7 --> N8[Step 8]",
          "  N8 --> N9[Step 9]",
          "  N9 --> N10[Step 10]",
          "```",
          "",
          "```mermaid",
          "graph TD",
          "  Broken -->",
          "```",
          "",
          "See `docs/flow.mmd` for the saved source.",
        ].join("\n")),
      }],
      [9, {
        kind: "shown",
        by: "show",
        content: [{
          type: "resource",
          uri: "meh://shown/flow.mmd",
          mime: "text/vnd.mermaid",
          data: { text: "graph LR\n  A[Start] --> B[End]" },
        }],
      }],
      [8, { kind: "turn_finished", outcome: "finished", usage }],
    ], now),
  };
}

const page = (title: string, html: string) => ({ type: "resource" as const, uri: `meh://shown/${title}`, mime: "text/html", data: { text: html } });

const BOARD_STILL: Card["preview"] = { mime: "image/svg+xml", data: { blob: { id: "blob-board", bytes: 9_000 } }, size: { width: 1040, height: 600 } };
const board = (name: string, { knowsCards, preview }: { knowsCards: boolean; preview?: Card["preview"] }): Block => {
  const file = "board://7/layers.json";
  const data: Data = { blob: { id: "blob-layers", bytes: layers.length } };
  return {
    type: "app",
    server: "kicad",
    uri: "ui://kicad/board.html",
    html: { text: boardPage(knowsCards) },
    domains: [],
    input: {},
    result: { content: [{ type: "text", text: "Drew the board" }], _meta: { "tools.meh/card": { name, file } } },
    card: { name, preview, drawn: { uri: file, mime: "application/octet-stream", data }, original: { mime: "application/x-kicad", data } },
  };
};
const model = (name: string, data: Data) => ({ type: "resource" as const, uri: `meh://shown/${name}`, mime: "model/gltf-binary", data });

const WIDGET = `<label>Rows <input type="range" min="1" max="9" value="4" oninput="rows.innerHTML = '<p>Row</p>'.repeat(this.value * 2)"></label><div id="rows"></div>`;

const MOCKS = `<style>nav{display:flex;gap:4px;margin-bottom:12px}main{display:flex;flex-wrap:wrap;gap:16px}main div{width:300px;height:460px;padding:24px 18px;border-radius:26px 26px 60px 26px;background:var(--ink)}</style>
<nav><button>A</button><button>B</button><button>C</button></nav><b>C. The page is the box</b><p>You write from the top, with no box at all.</p><main><div>Good afternoon.</div><div>Threads jump to the top when I open them on my phone.</div></main>`;

const DIAGRAM = `<!doctype html><html lang="en"><head><meta charset="utf-8"><title>Burst</title><style>
  .lanes { display: grid; grid-template-columns: auto 1fr; gap: 8px 16px; align-items: center; }
  .bar { height: 20px; border-radius: 4px; background: var(--raise-2); }
  .bar.asks { background: var(--series-1); }
  .box { margin-top: 16px; padding: 12px; border: 1px solid var(--line); border-radius: 8px; background: var(--raise-2); }
  small { color: var(--quiet); }
</style></head><body>
  <h3 style="margin-top:0">32 requests, one refresh</h3>
  <div class="lanes">
    ${Array.from({ length: 8 }, (_, i) => `<small>Request ${i + 1}</small><div class="bar${i ? "" : " asks"}" style="width:${i ? 60 - i * 4 : 60}%;margin-left:${i * 4}%"></div>`).join("")}
  </div>
  <div class="box">Hold time <input id="hold" type="range" min="1" max="9" value="4"> <code id="says">40 ms</code></div>
  <button id="more">Show the rest</button><div id="rest"></div>
  <script>
    hold.oninput = () => (says.textContent = hold.value * 10 + " ms");
    more.onclick = () => (rest.innerHTML = "<p>Another request</p>".repeat(10));
  </script>
</body></html>`;

function long(now: number): Scene {
  const lines: Line[] = [];
  for (let i = 0; i < 250; i++) {
    const ago = (250 - i) * 9;
    lines.push(
      [ago, { kind: "user_message", id: `u${i}`, device: DESK, content: text(`Message ${i}: now do the same for module ${i}, and keep the tests passing.`) }],
      [ago, { kind: "turn_started" }],
      [ago - 1, { kind: "step", id: `r${i}`, action: "read", subject: `src/module_${i}.rs`, status: "done" }],
      [ago - 2, { kind: "step", id: `e${i}`, action: "edit", subject: `src/module_${i}.rs`, status: "done", files: [{ path: `src/module_${i}.rs`, added: i % 40, removed: i % 13 }] }],
      [ago - 3, { kind: "step", id: `t${i}`, action: "run", subject: `cargo test module_${i}`, status: "done", brief: { tests: { passed: i + 1, failed: 0 } }, result: text(`test result: ok. ${i + 1} passed; 0 failed`) }],
      [ago - 4, { kind: "agent_message", id: `a${i}`, content: text(`Module ${i} is done.\n\n- The guard is in \`module_${i}.rs\`\n- **${i + 1} tests** cover it\n\n\`\`\`rust\nlet guard = inflight.entry(${i}).or_default();\nguard.wait().await?;\n\`\`\`\n\nOne thing to know: the old path stays until every caller has moved, so both exist for now.`) }],
      [ago - 4, { kind: "turn_finished", outcome: "finished", usage }],
    );
  }
  return scene("Five hundred messages", lines, now);
}

const MUCH = "Before I go on, here's what I found.\n\n1. The old tabs are linked from **14 pages**, and 3 of them are in emails that were already sent.\n2. `/settings/profile` is also what the desktop app opens.\n\n```ts\nredirect(\"/settings/profile\", \"/settings?tab=profile\");\n```\n\nA redirect keeps all of them working, but it has to stay for as long as those emails are around. Which pages should move first?";

function asking(before: Scene, question: string, choices: string[], now: number): Scene {
  const seq = before.summary.seq + 1;
  before.events.push({ seq, at_ms: now - MINUTE, kind: "asked", id: "q1", question, choices, pick: 0 });
  Object.assign(before.summary, { seq });
  return before;
}
