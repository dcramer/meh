// Recorded threads for the dev host and the browser tests. Between them they have every
// kind of event and block in meh-proto.

import type { Names } from "../src/bridge.ts";
import type { Block, Event, EventKind, Summary, Usage } from "../src/proto.ts";
import { HOSTILE_APP, HOSTILE_MARKDOWN } from "./hostile.ts";

export interface Scene {
  thread: string;
  summary: Summary;
  events: Event[];
  /** Sent bit by bit after loading, as an agent would. */
  live?: { message: string; text: string };
  /** Sent one after another after that, each with what it changes in the summary. */
  then?: [EventKind, Partial<Summary>?][];
}

const usage: Usage = { input: 1200, output: 800, cache_read: 40_000, cache_write: 900 };
const choice = { model: "claude-opus-5-5", effort: "high" };
const PROFILE = "01JPROFILE0000000000000001";
const PHONE = "01JDEVICE00000000000000001";
const DESK = "01JDEVICE00000000000000002";
const MINUTE = 60_000;

export const names: Names = {
  devices: { [PHONE]: "your phone", [DESK]: "this computer" },
  profiles: { [PROFILE]: { agent: "Claude", name: "Work Claude" } },
  models: { "claude-opus-5-5": "Opus", "claude-sonnet-5-5": "Sonnet" },
};

export const CHART = `<svg xmlns="http://www.w3.org/2000/svg" width="640" height="260" viewBox="0 0 640 260"><rect width="640" height="260" fill="#fff"/><g fill="none" stroke="#dcdad5"><path d="M50 40h560M50 100h560M50 160h560"/></g><path d="M50 60 130 72 210 58 290 80 370 190 450 198 530 201 610 200" fill="none" stroke="#1b7a99" stroke-width="3"/><g font-family="sans-serif" font-size="13" fill="#5e5c57"><text x="50" y="24">Token refreshes per second</text><text x="50" y="240">before</text><text x="560" y="240">after</text></g></svg>`;

/** What the host serves at /blob/<id>. */
export const blobs: Record<string, { mime: string; body: string }> = {
  "blob-chart": { mime: "image/svg+xml", body: CHART },
  "blob-log": { mime: "text/plain", body: Array.from({ length: 900 }, (_, i) => `[${i}] refresh account=${i % 32} waited=${i % 7}ms`).join("\n") },
};

/** Talks MCP Apps like a real one: initialize, take the input and result, draw, report its size. */
const BENCH_APP = `<!doctype html><meta charset="utf-8"><style>
:root{color-scheme:light dark}body{margin:0;font:13px system-ui;padding:14px 12px;color:light-dark(#1b1c1e,#eceae6);background:light-dark(#fff,#161719)}
div.row{display:grid;grid-template-columns:56px 1fr 40px;gap:10px;align-items:center;margin-bottom:10px}i{display:block;height:8px;border-radius:2px;background:light-dark(#76777c,#8a8c92)}
button{font:inherit;padding:4px 10px;margin-right:6px}</style><div id="rows"></div><button id="again">Run it again</button><button id="docs">Docs</button><button id="say">Ask about it</button><p id="out"></p>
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
  input: { burst: 32 },
  result: {
    content: [{ type: "text", text: "32 calls before, 1 after." }],
    structuredContent: { rows: [["Before", 32], ["After", 1]] },
  },
});

const chart = (title: string, value: unknown): Block => ({
  type: "resource", uri: `meh://shown/${title}`, mime: "application/vnd.meh.chart+json", data: { text: JSON.stringify(value) },
});
const text = (words: string): Block[] => [{ type: "text", text: words }];

type Line = [minutesAgo: number, kind: EventKind];

function scene(title: string, lines: Line[], now: number, more: Partial<Summary> = {}, live?: Scene["live"]): Scene {
  const first = lines[0]![0];
  const all: Line[] = [[first, { kind: "created", title, profile: PROFILE, choice }], ...lines];
  const events = all.map(([ago, kind], i): Event => ({ seq: i + 1, at_ms: now - ago * MINUTE, ...kind }));
  const summary: Summary = {
    seq: events.length, title, profile: PROFILE, choice, parent: null, running: false, question: null,
    waiting_since_ms: null, paused_until_ms: null, auto_resume: false, failed: false, pr: null, usage,
    last_active_ms: events.at(-1)!.at_ms, ...more,
  };
  const thread = `01JTHREAD${title.replace(/[^A-Za-z]/g, "").toUpperCase().padEnd(17, "0").slice(0, 17)}`;
  return { thread, summary, events, ...(live && { live }) };
}

export function scenes(now: number): Record<string, Scene> {
  const pr = { number: 482, url: "https://github.com/acme/api-server/pull/482", state: "draft", checks: "passing", changes_requested: false } as const;
  const half = Math.ceil(now / (30 * MINUTE)) * 30 * MINUTE;

  return {
    finished: scene("Fix token refresh race", [
      [14, { kind: "user_message", id: "m1", device: DESK, content: text("Two concurrent requests can both see an expired token and both refresh. Make refresh single-flight and add a test.") }],
      [14, { kind: "turn_started" }],
      [13.5, { kind: "agent_message", id: "m2", content: text("The refresh path in `auth/refresh.rs` has no guard. I'll share one in-flight refresh per account and add a test that fires 32 requests at once.") }],
      [13, { kind: "step", id: "s1", action: "read", subject: "src/auth/refresh.rs", status: "done" }],
      [12.8, { kind: "step", id: "s2", action: "search", subject: "refresh_token\\(", status: "done", result: text("src/auth/refresh.rs:41\nsrc/auth/mod.rs:12\nsrc/api/login.rs:88") }],
      [12, { kind: "step", id: "s3", action: "edit", subject: "src/auth/refresh.rs", status: "running" }],
      [11.8, { kind: "step", id: "s3", action: "edit", subject: "src/auth/refresh.rs", status: "done", files: [{ path: "src/auth/refresh.rs", added: 18, removed: 6 }], result: text("@@ -41,3 +41,5 @@\n     let key = account.id();\n-    let tok = fetch_new(account).await?;\n+    let tok = self.inflight\n+        .get_or_spawn(key, fetch_new(account))\n+        .await?;\n     self.cache.put(account, tok.clone());") }],
      [11, { kind: "subthread_started", thread: "01JTHREADWRITERACETEST0000", title: "Write race test" }],
      [6, { kind: "subthread_finished", thread: "01JTHREADWRITERACETEST0000", summary: "It added `tests/refresh_race.rs`." }],
      [5, { kind: "step", id: "s4", action: "run", subject: "cargo test -p api auth::refresh", status: "done", result: text("running 4 tests\ntest auth::refresh::single_flight ... ok\ntest auth::refresh::race_32 ... ok\ntest auth::refresh::expired ... ok\ntest auth::refresh::revoked ... ok\n\ntest result: ok. 4 passed; 0 failed; 0 ignored") }],
      [3, { kind: "step", id: "s5", action: "other", subject: "bench-tools.refresh_bench", status: "done", result: [app(BENCH_APP)] }],
      [1.2, { kind: "agent_message", id: "m3", content: text("Refresh is now single-flight: one call per burst instead of one per request. I opened a draft pull request.") }],
      [1, { kind: "pr_changed", pr, note: "Opened draft pull request #482." }],
      [1, { kind: "turn_finished", outcome: "finished", usage }],
    ], now, { pr }),

    question: scene("Bump sqlx to 0.9", [
      [19, { kind: "user_message", id: "m1", device: DESK, content: text("Bump sqlx to 0.9 across the workspace and fix whatever breaks.") }],
      [19, { kind: "turn_started" }],
      [18, { kind: "step", id: "s1", action: "edit", subject: "Cargo.toml", status: "done", files: ["Cargo.toml", "crates/api/Cargo.toml", "crates/db/Cargo.toml", "crates/jobs/Cargo.toml"].map((path) => ({ path, added: 1, removed: 1 })) }],
      [16, { kind: "step", id: "s2", action: "run", subject: "cargo build", status: "failed", result: text("error: `DATABASE_URL` must be set, or `cargo sqlx prepare` must have been run\n  --> crates/db/src/users.rs:14:5\n\nerror: could not compile `db` (lib) due to 2 previous errors") }],
      [6, { kind: "asked", id: "q1", question: "sqlx 0.9 removes the offline mode your CI uses (`SQLX_OFFLINE` in `ci.yml`). How should I handle it?", choices: ["Generate query data with `cargo sqlx prepare` and commit it", "Keep the macros on 0.8 for now", "Stop here, I'll look at it"], pick: 0 }],
    ], now, { running: true, question: "q1", waiting_since_ms: now - 6 * MINUTE }),

    paused: scene("Settings page redesign", [
      [70, { kind: "user_message", id: "m1", device: PHONE, content: text("Rebuild the settings page with the new form components.") }],
      [70, { kind: "turn_started" }],
      [69, { kind: "step", id: "s1", action: "read", subject: "app/settings/page.tsx", status: "done" }],
      [68.5, { kind: "step", id: "s2", action: "read", subject: "components/form.tsx", status: "done" }],
      [60, { kind: "step", id: "s3", action: "edit", subject: "app/settings/page.tsx", status: "done", files: [{ path: "app/settings/page.tsx", added: 122, removed: 87 }] }],
      [59, { kind: "agent_message", id: "m2", content: text("The page is on the new components. Next are the notification settings.") }],
      [52, { kind: "paused", window: "5-hour", until_ms: half, auto_resume: true }],
      [52, { kind: "turn_finished", outcome: "interrupted", usage }],
    ], now, { paused_until_ms: half, auto_resume: true }),

    running: scene("Rate limiter for login", [
      [3, { kind: "user_message", id: "m1", device: DESK, content: text("Add a rate limiter to /login: 5 attempts per minute per IP.") }],
      [3, { kind: "turn_started" }],
      [2.5, { kind: "agent_message", id: "m2", content: text("I'll look at how the other limits are done first.") }],
      [2, { kind: "step", id: "h1", action: "read", subject: "src/middleware/limits.ts", status: "done", helper: "Find existing limits" }],
      [2, { kind: "step", id: "h2", action: "read", subject: "src/middleware/index.ts", status: "done", helper: "Find existing limits" }],
      [1.9, { kind: "step", id: "h3", action: "search", subject: "rateLimit", status: "done", helper: "Find existing limits" }],
      [1.5, { kind: "step", id: "s1", action: "edit", subject: "src/routes/login.ts", status: "done", files: [{ path: "src/routes/login.ts", added: 24, removed: 2 }] }],
      [0.4, { kind: "step", id: "s2", action: "run", subject: "npm test -- login", status: "running" }],
    ], now, { running: true }, {
      message: "live1",
      text: "The limiter works, with **one catch**: behind the proxy every request has the same IP, so I read `X-Forwarded-For` instead.\n\n```ts\nconst ip = request.headers.get(\"x-forwarded-for\")?.split(\",\")[0] ?? request.ip;\n```\n\nThree things to know:\n\n1. It counts per IP, not per account.\n2. A blocked request gets a 429 with `Retry-After`.\n3. Counts live in memory, so they reset on deploy.",
    }),

    everything: scene("Everything the page can show", [
      [2000, { kind: "user_message", id: "m1", device: DESK, content: [...text("Here's the chart from staging.\nWhat's wrong with it? See https://example.com/dash?a=1 and\n\n```\n# not a heading\nerror: *not emphasis*\n```"), { type: "image", mime: "image/svg+xml", data: { text: CHART }, name: "staging.png" }] }],
      [2000, { kind: "turn_started" }],
      [1999, { kind: "agent_message", id: "m2", content: text("## What I found\n\nThe drop at the right is the fix landing. **Three** things stand out, and [the runbook](https://example.com/runbook) covers two:\n\n- Refreshes fall from 32 to 1\n  - only on hosts with the new build\n  - the rest follow on Thursday\n- [x] Latency is flat\n- [ ] Errors need a second look in [`refresh.rs`](src/auth/refresh.rs:41)\n\n| Host | Before | After |\n| :--- | ---: | ---: |\n| atlas | 32 | 1 |\n| build-02 | 31 | 1 |\n\n> A single-flight refresh means one caller does the work and the rest wait for it.\n\n```diff\n@@ -41 +41 @@\n-let tok = fetch_new(account).await?;\n+let tok = self.inflight.get_or_spawn(key).await?;\n```\n\n---\n\nThat's *all* of it.") }],
      [1998, { kind: "step", id: "s1", action: "run", subject: "cargo bench --bench refresh", status: "done", result: [...text("refresh/burst  time: [1.02 ms 1.04 ms 1.07 ms]"), { type: "image", mime: "image/svg+xml", data: { blob: { id: "blob-chart", bytes: 48_000 } }, name: "burst.svg" }] }],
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
      [1955, { kind: "paused", window: "5-hour", until_ms: now - 1900 * MINUTE, auto_resume: true }],
      [1955, { kind: "turn_finished", outcome: "interrupted", usage }],
      [1899, { kind: "resumed" }],
      [1899, { kind: "turn_started" }],
      [1890, { kind: "step", id: "s2", action: "run", subject: "npm run e2e", status: "running" }],
      [1880, { kind: "turn_finished", outcome: "interrupted", usage }],
      [60, { kind: "user_message", id: "m3", device: null, content: text("The **docs** thread needs the new option name. Is it `single_flight`?") }],
      [60, { kind: "turn_started" }],
      [58, { kind: "step", id: "s3", action: "run", subject: "cargo test --workspace", status: "failed", result: text("test result: FAILED. 40 passed; 2 failed; 0 ignored") }],
      [57, { kind: "turn_finished", outcome: "failed", error: "The model is overloaded. Try again in a minute.", usage }],
      [30, { kind: "pr_changed", pr: { ...pr, state: "open" }, note: "maria approved #482." }],
      [20, { kind: "pr_changed", pr: { ...pr, state: "open", checks: "failing" }, note: "Checks fail on #482: `test (linux)`." }],
      [15, { kind: "asked", id: "q3", question: "Should I look into the Linux failure?", choices: [], pick: null }],
      [10, { kind: "turn_finished", outcome: "finished", usage }],
    ], now, { choice: { model: "claude-sonnet-5-5", effort: "medium" }, pr: { ...pr, state: "open", checks: "failing" } }),

    // Everything that moves when it turns up. Slow it down in the dev host to look closely.
    arriving: {
      ...scene("Watch things arrive", [
        [1, { kind: "user_message", id: "m1", device: DESK, content: text("Bump sqlx to 0.9, and open a pull request when it builds.") }],
        [1, { kind: "turn_started" }],
      ], now, { running: true }),
      then: [
        [{ kind: "agent_message", id: "a1", content: text("I'll start with what breaks.") }],
        [{ kind: "step", id: "s1", action: "read", subject: "Cargo.toml", status: "done" }],
        [{ kind: "step", id: "s2", action: "run", subject: "cargo build", status: "running" }],
        [{ kind: "step", id: "s2", action: "run", subject: "cargo build", status: "done", result: text("    Finished `dev` profile in 4.1s") }],
        [{ kind: "asked", id: "q1", question: "sqlx 0.9 has no offline mode. How should CI get its query data?", choices: ["Generate it with `cargo sqlx prepare`", "Start Postgres in CI"], pick: 0 }, { question: "q1", waiting_since_ms: now }],
        [{ kind: "answered", id: "q1", answer: "Start Postgres in CI", device: PHONE }, { question: null, waiting_since_ms: null }],
        [{ kind: "pr_changed", pr: { ...pr, checks: "failing" }, note: "Checks failed on #482: `test (linux)`." }],
        [{ kind: "paused", window: "5-hour", until_ms: half, auto_resume: true }],
        [{ kind: "pr_changed", pr: { ...pr, state: "merged" }, note: "Merged #482." }],
        [{ kind: "turn_finished", outcome: "finished", usage }, { running: false }],
      ],
    },

    long: long(now),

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
    ], now, { running: true, question: "q1", waiting_since_ms: now - 4 * MINUTE }),
  };
}

function long(now: number): Scene {
  const lines: Line[] = [];
  for (let i = 0; i < 250; i++) {
    const ago = (250 - i) * 9;
    lines.push(
      [ago, { kind: "user_message", id: `u${i}`, device: DESK, content: text(`Message ${i}: now do the same for module ${i}, and keep the tests passing.`) }],
      [ago, { kind: "turn_started" }],
      [ago - 1, { kind: "step", id: `r${i}`, action: "read", subject: `src/module_${i}.rs`, status: "done" }],
      [ago - 2, { kind: "step", id: `e${i}`, action: "edit", subject: `src/module_${i}.rs`, status: "done", files: [{ path: `src/module_${i}.rs`, added: i % 40, removed: i % 13 }] }],
      [ago - 3, { kind: "step", id: `t${i}`, action: "run", subject: `cargo test module_${i}`, status: "done", result: text(`test result: ok. ${i + 1} passed; 0 failed`) }],
      [ago - 4, { kind: "agent_message", id: `a${i}`, content: text(`Module ${i} is done.\n\n- The guard is in \`module_${i}.rs\`\n- **${i + 1} tests** cover it\n\n\`\`\`rust\nlet guard = inflight.entry(${i}).or_default();\nguard.wait().await?;\n\`\`\`\n\nOne thing to know: the old path stays until every caller has moved, so both exist for now.`) }],
      [ago - 4, { kind: "turn_finished", outcome: "finished", usage }],
    );
  }
  return scene("Five hundred messages", lines, now);
}
