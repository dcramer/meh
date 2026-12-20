import type { Page } from "../src/bridge.ts";
import type { Event, Live, Summary } from "../src/proto.ts";
import { appOn } from "./apps.ts";
import { inBrief } from "./brief.ts";
import { type Scene, WORKING, names } from "./scenes.ts";
import { looks } from "./looks.ts";
import { many, script } from "./script.ts";

type Timed = Window & typeof globalThis & { meh: Page; timed: Cost; ipc?: { postMessage(message: string): void } };

export interface Cost {
  script: number;
  layout: number;
}

interface Spread {
  average: number;
  middle: number;
  nearly: number;
  most: number;
}

export interface Measured {
  browser: string;
  opens: { what: string; first: Cost; again: Cost; elements: number }[];
  frames: { what: string; count: number; script: Spread; layout: Spread }[];
  elements: number;
}

const short = location.search === "?short";
const page = (document.getElementById("page") as HTMLIFrameElement).contentWindow as Timed;
const frame = () => new Promise((resolve) => page.requestAnimationFrame(resolve));
const settled = async () => {
  await frame();
  await frame();
};
const elements = () => page.document.querySelectorAll("*").length;

function timed(act: () => void): Cost {
  page.timed.script = page.timed.layout = 0;
  const start = page.performance.now();
  act();
  page.timed.script += page.performance.now() - start;
  return page.timed;
}

const split = ({ script, layout }: Cost): Cost => ({ script: script - layout, layout });
const open = ({ thread, summary, events }: Scene) => split(timed(() => page.meh.hear({ tell: "load", thread, summary, events: events.map(inBrief), place: null, sending: [] })));

async function cost(act: () => void): Promise<Cost> {
  const spent = timed(act);
  await settled();
  return split(spent);
}

function spread(took: number[]): Spread {
  const sorted = took.toSorted((a, b) => a - b);
  const at = (share: number) => sorted[Math.min(sorted.length - 1, Math.floor(sorted.length * share))]!;
  return { average: took.reduce((a, b) => a + b, 0) / took.length, middle: at(0.5), nearly: at(0.95), most: at(1) };
}

const sum = (what: string, costs: Cost[]): Measured["frames"][number] => ({
  what, count: costs.length, script: spread(costs.map((cost) => cost.script)), layout: spread(costs.map((cost) => cost.layout)),
});

async function measure(): Promise<Measured> {
  const now = Date.now();
  const opens: Measured["opens"] = [];
  const long: Event[] = [];
  for (const told of script(400)) if ("event" in told && told.event.kind !== "turn_finished") long.push({ seq: long.length + 1, at_ms: now - 60_000, ...told.event } as Event);
  const going: Scene = { thread: "01JTHREADGOING000000000000", events: long, summary: { ...many(1, now).summary, seq: long.length, ...WORKING } };
  const threads: [string, Scene][] = [["50 turns", many(50, now)], ["200 turns", many(200, now)], ["800 turns", many(800, now)], ["one turn of 400 steps, still going", going]];
  for (const [what, scene] of threads) {
    const first = open(scene);
    await settled();
    const again: Cost[] = [];
    for (let i = 0; i < 5; i++) {
      again.push(open(scene));
      await settled();
    }
    opens.push({ what, first, again: again.toSorted((a, b) => a.script - b.script)[2]!, elements: elements() });
  }

  const frames: Measured["frames"] = [];
  const scene = many(200, now);
  open(scene);
  await settled();
  let seq = scene.events.length;
  const tell = (told: { event: object } | { live: Live }) => {
    if ("live" in told) return page.meh.hear({ tell: "live", live: told.live });
    const summary: Summary = { ...scene.summary, seq: ++seq, ...WORKING };
    page.meh.hear({ tell: "append", event: { seq, at_ms: Date.now(), ...told.event } as Event, summary });
  };
  const steps: Cost[] = [];
  for (const told of script(short ? 40 : 200)) steps.push(await cost(() => tell(told)));
  frames.push(sum("an event of a 200-step turn", steps));
  const count = elements();

  tell({ event: { kind: "user_message", id: "w", device: "d", content: [{ type: "text", text: "Write it down." }] } });
  tell({ event: { kind: "turn_started" } });
  const words: Cost[] = [];
  for (let i = 0; i < (short ? 60 : 300); i++) {
    const append = i % 30 === 29 ? "\n\n```ts\nconst guard = await inflight.entry(key);\n```\n\n" : i % 10 === 9 ? ".\n\nThen " : `some **more** words of \`it\`, `;
    words.push(await cost(() => page.meh.hear({ tell: "live", live: { live: "text", message: "words", append } })));
  }
  frames.push(sum("text of a long answer as it arrives", words));

  open(many(800, now));
  await settled();
  const box = page.document.querySelector(".scroll")!;
  const scrolls: Cost[] = [];
  for (let i = 0; i < (short ? 60 : 200); i++) scrolls.push(await cost(() => void (box.scrollTop -= 500)));
  frames.push(sum("scrolling up through 800 turns", scrolls));

  return { browser: navigator.userAgent, opens, frames, elements: count };
}

function holdStill() {
  const still = new page.CSSStyleSheet();
  still.replaceSync("*, ::before, ::after { animation: none !important; transition: none !important; }");
  page.document.adoptedStyleSheets.push(still);
}

async function start() {
  page.ipc = { postMessage() {} };
  holdStill();
  page.meh.hear({ tell: "start", token: "t", host: appOn("desktop", ""), look: looks.meh_dark, pace: 1, names });
  const result = await measure().catch((error: Error) => ({ error: `${error.message}\n${error.stack}` }));
  await fetch("/measured", { method: "POST", body: JSON.stringify(result) });
}
if (page.document.readyState === "complete" && page.meh) void start();
else document.getElementById("page")!.addEventListener("load", () => void start());
