import type { Event, EventKind, Live, Summary } from "../src/proto.ts";
import { type Scene, names } from "./scenes.ts";

export type Told = { event: EventKind } | { live: Live };

const PROFILE = Object.keys(names.profiles)[0]!;
const DESK = Object.keys(names.devices)[1]!;
const usage = { input: 1200, output: 800, cache_read: 40_000, cache_write: 900 };
const text = (words: string) => [{ type: "text", text: words } as const];

const summary = (seq: number, running: boolean): Summary => ({
  seq, title: "A long one", profile: PROFILE, choice: { model: "claude-opus-5-5", effort: "high" }, parent: null, running, question: null,
  waiting_since_ms: null, paused_until_ms: null, auto_resume: false, failed: false, pr: null, usage, last_active_ms: 0,
} as unknown as Summary);

export function script(steps = 200): Told[] {
  const told: Told[] = [];
  const event = (kind: EventKind) => void told.push({ event: kind });
  const plan = (done: number) => event({ kind: "plan", items: Array.from({ length: 6 }, (_, i) => ({ text: `Part ${i + 1} of the module`, status: i < done ? "done" : i === done ? "doing" : "pending" })) });
  event({ kind: "user_message", id: "you", device: DESK, content: text("Move every module to the new guard, and keep the tests passing.") });
  event({ kind: "turn_started" });
  plan(0);
  for (let i = 0; i < steps; i++) {
    if (i % 5 === 0) {
      const words = `Module ${i / 5} is next. Its guard is in \`module_${i / 5}.rs\`, and **two callers** still use the old one:\n\n- \`api/login.rs\`\n- \`jobs/refresh.rs\``;
      told.push({ live: { live: "thinking" } });
      for (let at = 0; at < words.length; at += 48) told.push({ live: { live: "text", message: `said${i}`, append: words.slice(at, at + 48) } });
      event({ kind: "agent_message", id: `said${i}`, content: text(words) });
    }
    const id = `step${i}`;
    const action = (["read", "search", "edit", "run", "other"] as const)[i % 5]!;
    const subject = [`/home/you/src/module_${i}.rs`, `old_guard_${i}`, `/home/you/src/module_${i}.rs`, `cargo test module_${i}`, "linear.get_issue"][i % 5]!;
    event({ kind: "step", id, action, subject, status: "running" });
    event({
      kind: "step", id, action, subject, status: i % 47 === 46 ? "failed" : "done",
      ...(action === "edit" && { files: [{ path: subject, added: i % 40, removed: i % 13 }] }),
      ...(action === "run" && { result: text(`${"running a test ... ok\n".repeat(200)}test result: ok. ${i} passed; 0 failed`) }),
    });
    if (i % 40 === 20) event({ kind: "shown", by: "preview", content: [{ type: "image", mime: "image/svg+xml", name: `page-${i}.png`, size: { width: 1280, height: 800 }, data: { blob: { id: `blob-screen-${(i / 20) % 8}`, bytes: 9 } } }] });
    if (i % 33 === 32) plan(Math.floor(i / 33));
    if (i === 60) event({ kind: "user_message", id: "more", device: DESK, queued: true, content: text("Leave `jobs` for last.") });
    if (i === 64) event({ kind: "delivered", messages: ["more"] });
    if (i === 120) event({ kind: "compacted" });
  }
  plan(6);
  event({ kind: "agent_message", id: "answer", content: text("Every module is on the new guard, and all tests pass.") });
  event({ kind: "turn_finished", outcome: "finished", usage });
  return told;
}

export function many(turns: number, now: number, stepsEach = 6): Scene {
  const events: Event[] = [];
  const add = (kind: EventKind) => void events.push({ seq: events.length + 1, at_ms: now - (turns * (stepsEach + 5) - events.length) * 20_000, ...kind });
  for (let i = 0; i < turns; i++) {
    add({ kind: "user_message", id: `u${i}`, device: DESK, content: text(`Message ${i}: now do the same for module ${i}, and keep the tests passing.`) });
    add({ kind: "turn_started" });
    for (let j = 0; j < stepsEach; j++) {
      const path = `src/module_${i}/part_${j}.rs`;
      add({ kind: "step", id: `s${i}/${j}`, action: j % 3 === 0 ? "read" : j % 3 === 1 ? "edit" : "run", subject: j % 3 === 2 ? `cargo test ${j}` : path, status: "done", ...(j % 3 === 1 && { files: [{ path, added: j + i, removed: j }] }), ...(j % 3 === 2 && { result: text("test result: ok. 4 passed; 0 failed") }) });
    }
    add({ kind: "agent_message", id: `a${i}`, content: text(`Module ${i} is done.\n\n- The guard is in \`module_${i}.rs\`\n- **${i + 1} tests** cover it\n\n\`\`\`rust\nlet guard = inflight.entry(${i}).or_default();\nguard.wait().await?;\n\`\`\`\n\nOne thing to know: the old path stays until every caller has moved, so both exist for now.`) });
    add({ kind: "turn_finished", outcome: "finished", usage });
  }
  return { thread: `01JTHREADMANY${String(turns).padStart(13, "0")}`, summary: { ...summary(events.length, false), last_active_ms: now }, events };
}
