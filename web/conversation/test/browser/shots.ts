import { mkdir } from "node:fs/promises";
import { join } from "node:path";
import { type Tab } from "./chrome.ts";
import { type Scene, card, shot, summaryAfter, workflowAt } from "../../dev/scenes.ts";
import { PR } from "../../src/pr-status.ts";
import type { Event, EventKind, PlanItem, PrStatus, Tell } from "../../src/proto.ts";
import { NOW, start } from "./host.ts";
import { atRest } from "./rest.ts";

const folder = process.argv[2] ?? "dist/shots";
const wanted = process.argv[3];
await mkdir(folder, { recursive: true });

const unfold = `document.querySelectorAll(".fold .act:enabled").forEach((b) => b.click());`;
const openAll = `${unfold} ${atRest} document.querySelectorAll(".log .step-line[aria-expanded=false]").forEach((b) => b.click());`;
const OPENS_ONE = `window.brings = () => {}; document.querySelector(".tile").click(); ${atRest} const { file } = posted.findLast((said) => said.call === "bringMedia");`;
const COMING_IN_3D = `const ways = [{ is: "coming", part: 0.3, words: "4 of 13 MB" }, { is: "stalled", part: 0.3, words: "4 of 13 MB" }]; window.brings = ({ file }) => meh.hear({ tell: "media", file, comes: ways.shift() }); document.querySelectorAll(".opens-viewer").forEach((b) => b.click())`;
const OFF = `meh.hear({ tell: "computer", name: "atlas", isOffline: true });`;
const ON_ATLAS = `meh.hear({ tell: "computer", name: "atlas", isOffline: false, localHost: "atlas.meh.localhost", opensPorts: true });`;
const TYPED = `${ON_ATLAS} const typed = document.querySelector(".secret input"); typed.value = "not-a-real-key-0000"; typed.dispatchEvent(new Event("input"));`;
const PASTED = `${ON_ATLAS} const pasted = new DataTransfer(); pasted.setData("text/plain", "-----BEGIN KEY-----\\nabc\\ndef\\n-----END KEY-----"); document.querySelector(".secret input").dispatchEvent(new ClipboardEvent("paste", { clipboardData: pasted, cancelable: true }));`;
const OPENED = `${ON_ATLAS} document.querySelector(".line .act[aria-expanded]").click()`;
const half = "The limiter works, with **one catch**: behind the proxy every request has the same IP, so I read `X-Forwarded-For` instead.\n\n```ts\nconst ip = request.hea";

const checks = ["licenses  1.3 s", "format  1.4 s", "conversation  1.4 s", "clippy  10.0 s"].map((line) => `  ok  ${line}`);
const output = checks.map((line) => line.trim()).join("\n");
const prints = (minutesAgo: number) => {
  const last_ms = NOW - minutesAgo * 60_000;
  return `meh.hear(${JSON.stringify({ tell: "printed", task: "b1", printed: { line: checks.at(-1)!.trim(), last_ms, silent_from_ms: last_ms + 5 * 60_000, command: "./dev test --staged", output } } satisfies Tell)})`;
};
const printsNow = prints(0);
const isSilent = prints(7);
const sendWorkflow = (running: number) => `meh.hear(${JSON.stringify({ tell: "workflow", task: "w1", progress: workflowAt(NOW, running) } satisfies Tell)})`;
const openAgent = `document.querySelector(".task .title").click(); document.querySelectorAll(".workflow .agent button")[1].click()`;

const pull = (status: PrStatus, title = card.title) => `meh.hear({ tell: "made", thread: THREAD, made: [${JSON.stringify({ ...card, title, icon: PR[status].icon, tone: PR[status].tone })}] })`;

const TWELVE = Array.from({ length: 12 }, (_, i): PlanItem => ({ text: `Move \`settings/part-${i + 1}.tsx\` to the new list`, status: i < 4 ? "done" : i === 4 ? "doing" : "pending" }));
const HAPPENS: Record<string, EventKind> = {
  PLANNED: { kind: "plan", items: TWELVE },
  PAUSED: { kind: "paused", window: "5-hour", until_ms: NOW + 90 * 60_000, auto_resume: true, tries_again: false },
  BACKGROUND: { kind: "background", tasks: [{ id: "b1", subject: "Run the whole test suite" }] },
  TAKEN: { kind: "delivered", messages: ["q1", "q2", "q3"] },
};
const happens = ({ events, summary }: Scene, what: string) => {
  const event: Event = { seq: events.length + 1, at_ms: NOW, ...HAPPENS[what]! };
  return `meh.hear({ tell: "append", event: ${JSON.stringify(event)}, summary: ${JSON.stringify(summaryAfter(summary, event))} })`;
};
const unsent = [
  { id: "u1", content: [{ type: "text", text: "Now run the whole suite a hundred times." }], waits_for: "atlas", not_sent: null },
  { id: "u2", content: [{ type: "image", mime: "image/svg+xml", data: { blob: "blob-screen-1", bytes: 1 } }, { type: "text", text: "And make it look like this." }], waits_for: null, not_sent: "There's a newer message." },
].map((message) => ({ ...message, at_ms: NOW, queued: false, starts: false, goes_back: false, busy: false, handed_to: null, is_only_here: false }));
const send = `meh.hear({ tell: "sending", messages: ${JSON.stringify(unsent)} })`;

const IS_OFF = `meh.hear({ tell: "absent", thread: THREAD, absent: { name: "atlas", why: "offline", since_ms: ${NOW - 8 * 60_000} } });`;
const oneSent = (more: object) => `meh.hear({ tell: "sending", messages: ${JSON.stringify([{ ...unsent[0], held: false, from: null, handed_to: null, is_only_here: false, ...more }])} });`;
const waitsForIt = oneSent({});
const isSentThere = oneSent({ busy: true, waits_for: null, handed_to: "atlas" });

const DRAWN = `return [...document.querySelectorAll(".is-mermaid")].every((box) => box.querySelector(".mermaid-img").src || !box.querySelector(".mermaid-err").hidden)`;
const OPEN_QUEUE = `document.querySelector(".tray-line").click();`;

const SHOTS: { name: string; scene: string; height: number; do?: string; inset?: number; joined?: boolean; platform?: "mobile"; until?: string }[] = [
  { name: "running", scene: "running", height: 760, do: `meh.hear({ tell: "live", live: { live: "thinking", summary: "Checking the existing rate-limit middleware so /login follows the same IP extraction behind the proxy. Running the login tests now to verify the 429 response and Retry-After header." } })` },
  { name: "watching", scene: "running", height: 860, do: `meh.hear({ tell: "live", live: ${JSON.stringify({ live: "text", message: "live1", append: half })} })` },
  { name: "delegated", scene: "delegated", height: 760 },
  { name: "handed-out", scene: "handedOut", height: 560 },
  { name: "needs-you-elsewhere", scene: "needsYou", height: 560 },
  { name: "crowded", scene: "crowded", height: 760, inset: 96, joined: true },
  { name: "crowded-open", scene: "crowded", height: 1700, inset: 96, joined: true, do: `document.querySelectorAll(".rest > button").forEach((b) => b.click())` },
  { name: "permission", scene: "permission", height: 280 },
  { name: "permission-again", scene: "permissionAgain", height: 280 },
  { name: "permission-elsewhere", scene: "permissionElsewhere", height: 280 },
  { name: "permission-long", scene: "permissionLong", height: 420 },
  { name: "permission-approved", scene: "permissionApproved", height: 280 },
  { name: "permission-done", scene: "permissionDone", height: 240 },
  { name: "permission-declined", scene: "permissionDeclined", height: 240 },
  { name: "permission-without-note", scene: "permissionWithoutNote", height: 360 },
  { name: "permission-out-of-reach", scene: "permissionOutOfReach", height: 240, do: IS_OFF },
  { name: "permission-forgotten", scene: "permissionForgotten", height: 280 },
  { name: "permission-over", scene: "permissionOver", height: 300 },
  { name: "permission-on-a-phone", scene: "permissionElsewhere", height: 340, platform: "mobile" },
  { name: "awaited-sign-in", scene: "awaitedSignIn", height: 320 },
  { name: "awaited-sign-in-phone", scene: "awaitedSignIn", height: 340, platform: "mobile" },
  { name: "awaited-key", scene: "awaitedKey", height: 320 },
  { name: "many-results", scene: "manyResults", height: 560 },
  { name: "your-turn", scene: "yourTurn", height: 760 },
  { name: "messages", scene: "messages", height: 760 },
  { name: "heard", scene: "heard", height: 1000 },
  { name: "task", scene: "task", height: 640 },
  { name: "task-long", scene: "longTask", height: 640 },
  { name: "heard-whole", scene: "heard", height: 1200, do: `document.querySelectorAll(".theirs .what > .link").forEach((b) => b.click())` },
  { name: "cut-short", scene: "cutShort", height: 620 },
  { name: "handed-back", scene: "handedBack", height: 760 },
  { name: "quiet", scene: "quiet", height: 560 },
  { name: "on-its-own", scene: "onItsOwn", height: 900 },
  { name: "on-its-own-open", scene: "onItsOwn", height: 1300, do: unfold },
  { name: "timers", scene: "timers", height: 560 },
  { name: "timers-open", scene: "timers", height: 560, do: unfold },
  { name: "screens", scene: "screens", height: 620 },
  { name: "screens-unfolded", scene: "screens", height: 900, do: unfold },
  { name: "finished", scene: "finished", height: 900 },
  { name: "pull-open", scene: "finished", height: 560, do: pull("ready", "fix(auth): Share one refresh for each account, and stop trying again once somebody has signed out of it") },
  { name: "pull-merged", scene: "finished", height: 560, do: pull("merged") },
  { name: "pull-closed", scene: "finished", height: 560, do: pull("closed") },
  { name: "pull-conflicts", scene: "finished", height: 560, do: pull("conflicts") },
  { name: "pull-queued", scene: "finished", height: 560, do: pull("queued") },
  { name: "opened", scene: "finished", height: 1000, do: unfold },
  { name: "steps", scene: "failure", height: 1100, do: openAll },
  { name: "looked", scene: "looked", height: 560 },
  { name: "looked-open", scene: "looked", height: 900, do: unfold },
  { name: "looked-all", scene: "looked", height: 2000, do: openAll },
  { name: "question", scene: "question", height: 760, inset: 96, joined: true },
  { name: "secret", scene: "question", height: 860, inset: 96, joined: true, do: `meh.hear({ tell: "reply", text: "the password is hunter2" })` },
  { name: "key", scene: "needsKey", height: 460 },
  { name: "key-phone", scene: "needsKey", height: 560, platform: "mobile" },
  { name: "key-typed", scene: "needsKey", height: 460, do: TYPED },
  { name: "key-typed-phone", scene: "needsKey", height: 560, platform: "mobile", do: TYPED },
  { name: "key-pasted", scene: "needsKey", height: 460, do: PASTED },
  { name: "key-shown", scene: "needsKey", height: 560, platform: "mobile", do: `${PASTED} document.querySelector(".secret .icon-button").click()` },
  { name: "key-going", scene: "needsKey", height: 460, do: `${TYPED} document.querySelector(".secret .main").click()` },
  { name: "key-offline", scene: "needsKey", height: 460, do: `meh.hear({ tell: "computer", name: "atlas", isOffline: true })` },
  { name: "key-failed-phone", scene: "needsKey", height: 560, platform: "mobile", do: `${TYPED} document.querySelector(".secret .main").click(); meh.hear({ tell: "secretTold", request: "k1", error: "can't reach atlas" })` },
  { name: "key-given", scene: "keyGiven", height: 460 },
  { name: "key-given-open", scene: "keyGiven", height: 560, do: OPENED },
  { name: "key-given-open-phone", scene: "keyGiven", height: 660, platform: "mobile", do: OPENED },
  { name: "key-expired", scene: "keyExpired", height: 560, do: OPENED },
  { name: "key-archived", scene: "keyArchived", height: 560, do: OPENED },
  { name: "key-declined", scene: "keyDeclined", height: 560, do: OPENED },
  { name: "question-withdrawn", scene: "withdrawn", height: 460 },
  { name: "question-dismissed", scene: "dismissed", height: 460 },
  { name: "question-dismissed-open", scene: "dismissed", height: 460, do: `document.querySelector(".line .act[aria-expanded]").click()` },
  { name: "question-apart", scene: "question", height: 760, inset: 130 },
  { name: "question-reading", scene: "asksInLong", height: 760, inset: 96, joined: true, do: `document.querySelector(".scroll").scrollTop -= 700` },
  { name: "question-phone", scene: "asksInLong", height: 460, inset: 8, platform: "mobile" },
  { name: "question-reading-phone", scene: "asksInLong", height: 460, inset: 8, platform: "mobile", do: `document.querySelector(".scroll").scrollTop -= 700` },
  { name: "question-much-phone", scene: "asksMuch", height: 460, inset: 8, platform: "mobile" },
  { name: "question-last", scene: "asksLast", height: 760, inset: 96, joined: true },
  { name: "question-much", scene: "asksMuch", height: 760, inset: 96, joined: true },
  { name: "suggested", scene: "suggested", height: 640 },
  { name: "suggested-starting", scene: "suggested", height: 640, do: `document.querySelector(".suggestions .acts .button").click()` },
  { name: "offered", scene: "offered", height: 640, inset: 96, joined: true },
  { name: "offer-settled", scene: "settled", height: 640 },
  { name: "answered", scene: "answered", height: 900, inset: 96 },
  { name: "parent-answered", scene: "parentAnswered", height: 640 },
  { name: "asks-about-page", scene: "asksAboutPage", height: 860, inset: 96, joined: true },
  { name: "asks-about-page-top", scene: "asksAboutPage", height: 1500 },
  { name: "asks-about-page-phone", scene: "asksAboutPage", height: 660, inset: 96, joined: true, platform: "mobile" },
  { name: "shown-page", scene: "shownPages", height: 900 },
  { name: "artifacts", scene: "artifacts", height: 760 },
  { name: "models", scene: "models", height: 1000 },
  { name: "models-phone", scene: "models", height: 800, platform: "mobile" },
  { name: "board", scene: "board", height: 1000 },
  { name: "board-phone", scene: "board", height: 800, platform: "mobile" },
  { name: "board-live", scene: "board", height: 1000, do: `document.querySelectorAll(".opens-viewer").forEach((b) => b.click())` },
  { name: "boards", scene: "boards", height: 1400 },
  { name: "models-live", scene: "models", height: 1000, do: `document.querySelectorAll(".opens-viewer").forEach((b) => b.click())` },
  { name: "models-coming", scene: "models", height: 1000, do: COMING_IN_3D },
  { name: "models-coming-phone", scene: "models", height: 800, platform: "mobile", do: COMING_IN_3D },
  { name: "folded", scene: "folded", height: 760 },
  { name: "folded-open", scene: "folded", height: 1000, do: `document.querySelectorAll(".details > button").forEach((b) => b.click())` },
  { name: "replies", scene: "replies", height: 820, inset: 96, joined: true },
  { name: "failure", scene: "failure", height: 560 },
  { name: "queue", scene: "queue", height: 900, inset: 96, joined: true },
  { name: "queue-phone", scene: "queue", height: 660, inset: 8, platform: "mobile" },
  { name: "queue-phone-open", scene: "queue", height: 660, inset: 8, platform: "mobile", do: OPEN_QUEUE },
  { name: "queue-phone-editing", scene: "queue", height: 660, inset: 8, platform: "mobile", do: `${OPEN_QUEUE} document.querySelector(".tray [title=Edit]").click()` },
  { name: "queue-phone-long", scene: "queue", height: 420, inset: 8, platform: "mobile", do: `${OPEN_QUEUE} document.querySelector(".tray li:nth-child(2) .tray-words").click()` },
  { name: "queue-phone-unsent", scene: "queue", height: 660, inset: 8, platform: "mobile", do: send },
  { name: "queue-phone-unsent-open", scene: "queue", height: 660, inset: 8, platform: "mobile", do: `${send}; ${OPEN_QUEUE}` },
  { name: "editing", scene: "queue", height: 900, inset: 96, joined: true, do: `[...document.querySelectorAll(".tray button")].find((b) => b.title === "Edit").click()` },
  { name: "editing-picture", scene: "queue", height: 900, inset: 96, joined: true, do: `[...document.querySelectorAll(".tray button")].findLast((b) => b.title === "Edit").click()` },
  { name: "goal", scene: "goal", height: 560, inset: 96, joined: true },
  { name: "goal-queued", scene: "goalQueued", height: 560, inset: 96, joined: true },
  { name: "goal-editing", scene: "goal", height: 560, inset: 96, joined: true, do: `document.querySelector(".goal [title='Edit the goal']").click()` },
  { name: "goal-stuck", scene: "goalStuck", height: 560, inset: 96, joined: true },
  { name: "goal-paused", scene: "goalPaused", height: 560, inset: 96, joined: true },
  { name: "goal-met", scene: "goalMet", height: 560, inset: 96 },
  { name: "goal-phone", scene: "goal", height: 660, inset: 8, platform: "mobile" },
  { name: "goal-queued-phone", scene: "goalQueued", height: 660, inset: 8, platform: "mobile" },
  { name: "goal-phone-open", scene: "goalStuck", height: 660, inset: 8, platform: "mobile", do: `document.querySelector(".goal").click()` },
  { name: "goal-phone-editing", scene: "goal", height: 660, inset: 8, platform: "mobile", do: `document.querySelector(".goal").click(); [...document.querySelectorAll(".goal-actions button")].find((b) => b.textContent === "Edit").click()` },
  { name: "queue-apart", scene: "queue", height: 900, inset: 130 },
  { name: "taken", scene: "queue", height: 900, inset: 96, joined: true, do: `document.querySelector(".tray [title=Edit]").click(); TAKEN` },
  { name: "plan-long", scene: "queue", height: 760, inset: 96, joined: true, do: "PLANNED" },
  { name: "plan-paused", scene: "queue", height: 900, inset: 96, joined: true, do: "PAUSED" },
  { name: "plan-background", scene: "queue", height: 900, inset: 96, joined: true, do: "BACKGROUND" },
  { name: "unsent", scene: "finished", height: 700, inset: 96, joined: true, do: send },
  { name: "device-off", scene: "finished", height: 560, inset: 96, joined: true, do: IS_OFF },
  { name: "device-off-waits", scene: "finished", height: 560, inset: 96, joined: true, do: `${IS_OFF} ${waitsForIt}` },
  { name: "device-off-phone", scene: "finished", height: 560, inset: 8, platform: "mobile", do: IS_OFF },
  { name: "device-off-waits-phone", scene: "finished", height: 560, inset: 8, platform: "mobile", do: `${IS_OFF} ${waitsForIt}` },
  { name: "device-off-sheet-phone", scene: "finished", height: 560, inset: 8, platform: "mobile", do: `${IS_OFF} ${waitsForIt} await new Promise(requestAnimationFrame); ${OPEN_QUEUE}` },
  { name: "silent-phone", scene: "finished", height: 560, inset: 8, platform: "mobile", do: `${isSentThere} await new Promise(requestAnimationFrame); passes(5000);` },
  { name: "unsent-queue", scene: "queue", height: 900, inset: 96, joined: true, do: send },
  { name: "waiting", scene: "waiting", height: 760 },
  { name: "waiting-many", scene: "waitingMany", height: 560 },
  { name: "waiting-many-open", scene: "waitingMany", height: 560, do: `document.querySelector(".waits-summary .act")?.click()` },
  { name: "starting", scene: "starting", height: 560 },
  { name: "held-away", scene: "held", height: 560 },
  { name: "agent-off", scene: "agentOff", height: 560 },
  { name: "limited", scene: "limited", height: 560 },
  { name: "background", scene: "background", height: 560, do: printsNow },
  { name: "background-open", scene: "background", height: 560, do: `${isSilent}; document.querySelector(".task .title").click()` },
  { name: "helpers", scene: "helpers", height: 560 },
  { name: "helpers-open", scene: "helpers", height: 760, do: `document.querySelectorAll(".task .title").forEach((title) => title.click())` },
  { name: "helpers-open-phone", scene: "helpers", height: 660, platform: "mobile", do: `document.querySelectorAll(".task .title").forEach((title) => title.click())` },
  { name: "workflow", scene: "workflow", height: 560, do: sendWorkflow(4) },
  { name: "workflow-open", scene: "workflow", height: 700, do: `${sendWorkflow(4)}; ${openAgent}` },
  { name: "workflow-open-phone", scene: "workflow", height: 760, platform: "mobile", do: `${sendWorkflow(4)}; ${openAgent}` },
  { name: "workflow-large", scene: "workflow", height: 700, do: `${sendWorkflow(28)}; document.querySelector(".task .title").click()` },
  { name: "background-long", scene: "backgroundLong", height: 560, do: isSilent },
  { name: "background-beside", scene: "backgroundBeside", height: 560, do: printsNow },
  { name: "paused", scene: "paused", height: 560 },
  { name: "cut-off", scene: "cutOff", height: 640, do: unfold },
  { name: "plan-used-up", scene: "planUsedUp", height: 560 },
  { name: "signed-out", scene: "signedOut", height: 560 },
  { name: "gallery", scene: "gallery", height: 1700 },
  { name: "cleared", scene: "cleared", height: 1500 },
  { name: "cleared-open", scene: "cleared", height: 2600, do: openAll },
  { name: "expired", scene: "expired", height: 1100 },
  { name: "cleared-partly", scene: "partlyCleared", height: 640 },
  { name: "offline", scene: "offline", height: 900, do: OFF },
  { name: "offline-open", scene: "offline", height: 1000, do: `${OFF} window.steps = {}; ${openAll}` },
  { name: "offline-several", scene: "severalOffline", height: 560, do: OFF },
  { name: "no-preview", scene: "noPreview", height: 560 },
  { name: "viewer-coming", scene: "noPreview", height: 760, do: `${OPENS_ONE} meh.hear({ tell: "media", file, comes: { is: "coming", part: 1 / 3, words: "6 of 18 MB" } })` },
  { name: "viewer-stalled", scene: "noPreview", height: 760, do: `${OPENS_ONE} meh.hear({ tell: "media", file, comes: { is: "stalled", part: 1 / 3, words: "6 of 18 MB" } })` },
  { name: "viewer", scene: "gallery", height: 760, do: `document.querySelectorAll(".several .tile")[1].click()` },
  { name: "viewer-alone", scene: "gallery", height: 760, do: `document.querySelector(".one .tile").click()` },
  { name: "viewer-many", scene: "gallery", height: 760, do: `[...document.querySelectorAll(".tile")].at(-1).click()` },
  { name: "viewer-zoomed", scene: "gallery", height: 760, do: `document.querySelectorAll(".several .tile")[0].click(); ${atRest} document.querySelector(".viewer [title='Zoom in']").click(); document.querySelector(".viewer [title='Zoom in']").click()` },
  { name: "picture-in-panel", scene: "gallery", height: 760, do: `meh.hear({ tell: "only", thread: THREAD, at: { seq: 1, index: 0 }, block: ${JSON.stringify(shot(1))} })` },
  { name: "video", scene: "video", height: 640 },
  { name: "video-playing", scene: "video", height: 640, do: `document.querySelector(".video-play")?.click()` },
  { name: "audio", scene: "audio", height: 560 },
  { name: "audio-panel", scene: "audio", height: 480, do: `meh.hear({ tell: "only", thread: THREAD, at: { seq: 3, index: 0 }, block: { type: "resource", uri: "meh://shown/theme_song.wav", mime: "audio/wav", data: { blob: { id: "audio-demo-theme", bytes: 4800000, text: false } } } })` },
  { name: "widgets", scene: "widgets", height: 640 },
  { name: "widgets-rows", scene: "widgets", height: 680, do: `document.querySelector(".widget-nav[aria-label='Previous widget']").click()` },
  { name: "widgets-picker", scene: "widgets", height: 680, do: `document.querySelector(".widget-picker-trigger").click()` },
  { name: "long", scene: "long", height: 900, inset: 96, do: `document.querySelector(".scroll").scrollTop -= 1200` },
  { name: "mermaid", scene: "mermaid", height: 2600, until: DRAWN },
  { name: "mermaid-kinds", scene: "mermaidKinds", height: 3000, until: DRAWN },
  { name: "mermaid-phone", scene: "mermaid", height: 2600, platform: "mobile", until: DRAWN },
  { name: "mermaid-open", scene: "mermaid", height: 760, until: DRAWN, do: `document.querySelectorAll(".mermaid-canvas")[0].click()` },
  { name: "mermaid-pointed-at", scene: "mermaid", height: 2600, until: DRAWN, do: `document.querySelectorAll(".is-mermaid .code-acts button")[3].focus()` },
  { name: "everything", scene: "everything", height: 4600 },
];

async function shoot(tab: Tab, name: string) {
  await tab.screenshot(join(folder, `${name}.png`));
  if (tab.errors.length) console.log(name, tab.errors);
}

const host = await start();
try {
  for (const { name, scene, height, do: act, inset, joined = false, platform, until } of SHOTS) {
    if (wanted && wanted !== name) continue;
    for (const [theme, width] of [["meh_dark", 1000], ["meh_light", 1000], ["meh_dark", 360], ["meh_light", 360]] as const) {
      if (platform === "mobile" && width > 360) continue;
      const { tab, scene: open } = await host.open(scene, { theme, height: width === 360 ? Math.round(height * 1.15) : height, width, ...(platform && { platform }) });
      if (inset) await tab.run(`meh.hear({ tell: "inset", bottom: ${inset}, joined: ${joined} })`);
      await tab.run(atRest);
      if (until) await tab.until(until);
      if (act) await tab.run(act in HAPPENS ? happens(open, act) : act.replace("THREAD", JSON.stringify(open.thread)).replace("TAKEN", happens(open, "TAKEN")));
      await tab.run(atRest);
      await shoot(tab, `${name}-${theme}-${width}`);
      await tab.close();
    }
  }
} finally {
  await host.close();
}
