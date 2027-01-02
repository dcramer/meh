import { type ChildProcess, spawn } from "node:child_process";
import { writeFile } from "node:fs/promises";
import type { Socket } from "node:net";
import { CHROME } from "./installed.ts";
import { IS_STUCK_MS } from "./rest.ts";
import { temporary } from "./temporary.ts";

type Point = { x: number; y: number };

const isOnAMac = process.platform === "darwin";
const HAS_A_MOUSE = "--blink-settings=primaryHoverType=2,availableHoverTypes=2,primaryPointerType=4,availablePointerTypes=4";
const DRAWS_WITH_THE_SCREEN_OFF = "--disable-backgrounding-occluded-windows";
const KEEPS_TABS_BEHIND_AS_FAST = "--disable-renderer-backgrounding";
const DRAWS_3D_WITHOUT_A_GPU = "--enable-unsafe-swiftshader";
const SCROLLBARS_TAKE_ROOM = "--disable-features=OverlayScrollbar";
const LEAVES_THE_KEYCHAIN_ALONE = "--use-mock-keychain";
const LEAVES_GOOGLES_UPDATER_ALONE = "--disable-updater-scheduler";
type Reply = { result: any } | { error: { message: string } };

export class Tab {
  #socket: WebSocket;
  #next = 1;
  #waiting = new Map<number, { answer: (reply: Reply) => void; sessionId?: string }>();
  #loaded: { resolve: () => void; reject: (error: Error) => void } | null = null;
  #closed: Promise<void>;
  readonly errors: string[] = [];
  readonly requests: string[] = [];

  private constructor(socket: WebSocket) {
    this.#socket = socket;
    socket.onmessage = ({ data }) => {
      const message = JSON.parse(data);
      if (message.id) {
        this.#waiting.get(message.id)?.answer(message);
        this.#waiting.delete(message.id);
      } else if (message.method === "Runtime.exceptionThrown") {
        this.errors.push(message.params.exceptionDetails.exception?.description ?? message.params.exceptionDetails.text);
      } else if (message.method === "Network.requestWillBeSent") {
        this.requests.push(message.params.request.url);
      } else if (message.method === "Target.attachedToTarget") {
        this.#prepare(message.params.sessionId).catch(unlessTheFrameIsGone);
      } else if (message.method === "Runtime.executionContextCreated" && message.sessionId && message.params.context.auxData?.isDefault) {
        this.#frames.add(message.sessionId);
      } else if (message.method === "Runtime.executionContextsCleared") {
        this.#frames.delete(message.sessionId);
      } else if (message.method === "Target.detachedFromTarget") {
        this.#frames.delete(message.params.sessionId);
        this.#giveUpOn((sessionId) => sessionId === message.params.sessionId, FRAME_IS_GONE);
      } else if (message.method === "Page.loadEventFired" && !message.sessionId) {
        this.#loaded?.resolve();
        this.#loaded = null;
      }
    };
    this.#closed = new Promise((resolve) => (socket.onclose = () => {
      this.#giveUpOn(() => true, "The tab closed.");
      this.#loaded?.reject(new Error("Page.reload: The tab closed."));
      this.#loaded = null;
      resolve();
    }));
  }

  #giveUpOn(isGone: (sessionId?: string) => boolean, message: string) {
    for (const [id, { answer, sessionId }] of this.#waiting) {
      if (!isGone(sessionId)) continue;
      this.#waiting.delete(id);
      answer({ error: { message } });
    }
  }

  static async open(address: string): Promise<Tab> {
    const socket = new WebSocket(address);
    await new Promise((resolve, reject) => {
      socket.onopen = resolve;
      socket.onerror = reject;
    });
    const tab = new Tab(socket);
    for (const domain of ["Page", "Runtime", "Network"]) await tab.send(`${domain}.enable`);
    return tab;
  }

  #everywhere: string[] = [];
  #frames = new Set<string>();
  #wantsLessMotion = false;

  async inject(source: string) {
    this.#everywhere.push(source);
    await this.send("Page.addScriptToEvaluateOnNewDocument", { source });
    await this.send("Target.setAutoAttach", { autoAttach: true, waitForDebuggerOnStart: true, flatten: true });
  }

  async #prepare(sessionId: string) {
    await this.send("Page.enable", {}, sessionId);
    await this.send("Runtime.enable", {}, sessionId);
    if (this.#wantsLessMotion) {
      await this.send("Emulation.setEmulatedMedia", { features: [{ name: "prefers-reduced-motion", value: "reduce" }] }, sessionId);
    }
    for (const source of this.#everywhere) {
      await this.send("Page.addScriptToEvaluateOnNewDocument", { source, runImmediately: true }, sessionId);
    }
    await this.send("Runtime.runIfWaitingForDebugger", {}, sessionId);
  }

  async send(method: string, params: object = {}, sessionId?: string): Promise<any> {
    if (this.#socket.readyState !== WebSocket.OPEN) throw new Error(`${method}: The tab closed.`);
    const id = this.#next++;
    const reply = new Promise<Reply>((resolve) => this.#waiting.set(id, { answer: resolve, sessionId }));
    this.#socket.send(JSON.stringify({ id, method, params, sessionId }));
    const got = await soon(reply, () => `${method} never got an answer: ${JSON.stringify(params).slice(0, 400)}`);
    if ("error" in got) throw new Error(`${method}: ${got.error.message}`);
    return got.result;
  }

  async run<T = any>(code: string, sessionId?: string): Promise<T> {
    const { result, exceptionDetails } = await this.send("Runtime.evaluate", {
      expression: `(async () => { ${code} })()`, awaitPromise: true, returnByValue: true, userGesture: false,
    }, sessionId);
    if (exceptionDetails) throw new Error(exceptionDetails.exception?.description ?? exceptionDetails.text);
    return result.value;
  }

  async processorTime(work: () => Promise<unknown>): Promise<number> {
    await this.send("Performance.enable", { timeDomain: "threadTicks" });
    const before = await this.#taskTime();
    await work();
    return (await this.#taskTime()) - before;
  }

  async #taskTime(): Promise<number> {
    const { metrics }: { metrics: { name: string; value: number }[] } = await this.send("Performance.getMetrics");
    return metrics.find(({ name }) => name === "TaskDuration")!.value * 1000;
  }

  until<T = any>(code: string): Promise<T> {
    return until(code, () => this.run<T>(code));
  }

  untilInFrame<T = any>(code: string): Promise<T> {
    return until(code, async () => (this.#frames.size ? this.inFrame<T>(code).catch(unlessItWasReplaced) : null) as T);
  }

  untilInFrameOrGone(code: string): Promise<unknown> {
    return until(code, async () => !this.#frames.size || (await this.inFrame(code).catch(unlessItWasReplaced)));
  }

  #isTouched = false;

  async size(width: number, height: number) {
    await this.send("Emulation.setDeviceMetricsOverride", { width, height, deviceScaleFactor: 1, mobile: this.#isTouched });
  }

  async isTouched() {
    this.#isTouched = true;
    await this.send("Emulation.setTouchEmulationEnabled", { enabled: true, maxTouchPoints: 5 });
  }

  async wantsLessMotion() {
    this.#wantsLessMotion = true;
    const params = { features: [{ name: "prefers-reduced-motion", value: "reduce" }] };
    await this.send("Emulation.setEmulatedMedia", params);
    for (const frame of this.#frames) await this.send("Emulation.setEmulatedMedia", params, frame).catch(unlessTheFrameIsGone);
  }

  async clickInFrame(button: string, dragged: Point = { x: 0, y: 0 }) {
    const at = (await until(`the pointer is on ${button} in the frame`, async () => {
      const at = await this.#placeInFrame(button);
      await this.#mouse("mouseMoved", at);
      return (await this.#pointerIsOn(button)) && at;
    })) as Point;
    const to = { x: at.x + dragged.x, y: at.y + dragged.y };
    await this.#mouse("mousePressed", at);
    if (dragged.x || dragged.y) await this.send("Input.dispatchMouseEvent", { type: "mouseMoved", ...to, button: "left", buttons: 1 });
    await this.#mouse("mouseReleased", to);
  }

  async pressHost(at: Point) {
    await this.#mouse("mousePressed", at);
    await this.#mouse("mouseReleased", at);
  }

  inFrame<T = any>(code: string): Promise<T> {
    return this.run<T>(code, this.#onlyFrame);
  }

  get #onlyFrame(): string {
    const [frame, ...others] = this.#frames;
    if (!frame || others.length) throw new Error(`Expected one frame, found ${this.#frames.size}.`);
    return frame;
  }

  async #placeInFrame(button: string): Promise<Point> {
    const frame = await this.run<Point>("const r = document.querySelector('iframe').getBoundingClientRect(); return { x: r.x, y: r.y }");
    const inside = await this.#middle(button, this.#onlyFrame);
    return { x: frame.x + inside.x, y: frame.y + inside.y };
  }

  #pointerIsOn(button: string): Promise<boolean> {
    return this.run(`return document.querySelector(${JSON.stringify(button)}).matches(":hover")`, this.#onlyFrame);
  }

  async #mouse(type: "mouseMoved" | "mousePressed" | "mouseReleased", { x, y }: Point, clickCount = 1) {
    const pressed = type === "mouseMoved" ? {} : { button: "left", clickCount };
    await this.send("Input.dispatchMouseEvent", { type, x, y, ...pressed });
  }

  async #middle(on: string, sessionId?: string): Promise<Point> {
    return this.run<Point>(`const r = document.querySelector(${JSON.stringify(on)}).getBoundingClientRect(); return { x: r.x + r.width / 2, y: r.y + r.height / 2 }`, sessionId);
  }

  async mouse(on: string, by: Point = { x: 0, y: 0 }): Promise<void> {
    const from = await this.#middle(on);
    const to = { x: from.x + by.x, y: from.y + by.y };
    await this.#mouse("mouseMoved", from);
    await this.#mouse("mousePressed", from);
    if (by.x || by.y) await this.send("Input.dispatchMouseEvent", { type: "mouseMoved", ...to, button: "left", buttons: 1 });
    await this.#mouse("mouseReleased", to);
  }

  async wheel(on: string, deltaY: number, off: Point = { x: 0, y: 0 }) {
    const { x, y } = await this.#middle(on);
    await this.send("Input.dispatchMouseEvent", { type: "mouseWheel", x: x + off.x, y: y + off.y, deltaX: 0, deltaY });
  }

  async fingers(on: string, from: Point[], to: Point[]) {
    const { x, y } = await this.#middle(on);
    const at = (part: number) => from.map((one, id) => ({ id, x: x + one.x + (to[id]!.x - one.x) * part, y: y + one.y + (to[id]!.y - one.y) * part }));
    await this.send("Input.dispatchTouchEvent", { type: "touchStart", touchPoints: at(0) });
    for (const part of [0.25, 0.5, 0.75, 1]) await this.send("Input.dispatchTouchEvent", { type: "touchMove", touchPoints: at(part) });
    await this.send("Input.dispatchTouchEvent", { type: "touchEnd", touchPoints: [] });
  }

  async fingersInFrame(on: string, from: Point[], to: Point[]) {
    await this.run(`document.querySelector(${JSON.stringify(on)}).scrollIntoView({ block: "center" })`);
    const { x, y } = await this.#middle(on);
    const begins = { x: x + from[0]!.x, y: y + from[0]!.y };
    await this.inFrame("window.wasTouched = false; addEventListener('pointerdown', () => (window.wasTouched = true), true)");
    await until("the frame gets what touches it", async () => {
      await this.send("Input.dispatchTouchEvent", { type: "touchStart", touchPoints: [begins] });
      await this.send("Input.dispatchTouchEvent", { type: "touchEnd", touchPoints: [] });
      return this.inFrame<boolean>("return window.wasTouched");
    });
    await this.fingers(on, from, to);
  }

  async tapTwice(on: string, heldMs = 50) {
    const at = await this.#middle(on);
    const began = Date.now();
    for (const pressed of [began, began + heldMs + 100]) {
      await this.send("Input.dispatchTouchEvent", { type: "touchStart", touchPoints: [at], timestamp: pressed / 1000 });
      await this.send("Input.dispatchTouchEvent", { type: "touchEnd", touchPoints: [], timestamp: (pressed + heldMs) / 1000 });
    }
  }

  #inside(on: string) {
    return this.run<Point>(`const r = document.querySelector(${JSON.stringify(on)}).getBoundingClientRect(); return { x: r.x + 20, y: r.y + 12 }`);
  }

  async pointAt(on: string) {
    await this.#mouse("mouseMoved", await this.#inside(on));
  }

  async rightClick(on: string) {
    const at = await this.#inside(on);
    for (const type of ["mousePressed", "mouseReleased"]) await this.send("Input.dispatchMouseEvent", { type, ...at, button: "right", clickCount: 1 });
  }

  async tripleClick(on: string) {
    const at = await this.#inside(on);
    for (const clickCount of [1, 2, 3]) for (const type of ["mousePressed", "mouseReleased"] as const) await this.#mouse(type, at, clickCount);
  }

  async key(key: string) {
    await this.send("Input.dispatchKeyEvent", { type: "keyDown", key, text: key.length === 1 ? key : undefined });
    await this.send("Input.dispatchKeyEvent", { type: "keyUp", key });
  }

  async reload() {
    const loaded = new Promise<void>((resolve, reject) => {
      this.#loaded = { resolve, reject };
    });
    try {
      await this.send("Page.reload");
      await soon(loaded, () => "Page.reload never finished loading.");
    } finally {
      this.#loaded = null;
    }
  }

  async close() {
    if (this.#socket.readyState === WebSocket.OPEN) this.#socket.send(JSON.stringify({ id: this.#next++, method: "Page.close" }));
    await soon(this.#closed, () => "The tab never closed.");
  }

  async screenshot(path: string) {
    const { data } = await this.send("Page.captureScreenshot", { format: "png" });
    await writeFile(path, Buffer.from(data, "base64"));
  }
}

const keepsTheMacAwakeWith = ({ pid }: ChildProcess) => void spawn("caffeinate", ["-i", "-s", "-w", `${pid}`], { stdio: "ignore" }).unref();
const letGoOf = (whatOthersMayKeepOpen: Socket) => void whatOthersMayKeepOpen.unref();

const FRAME_IS_GONE = "Session with given id not found.";

function unlessItWasReplaced(error: Error): null {
  if (!/Session with given id not found|Inspected target navigated or closed/.test(error.message)) throw error;
  return null;
}

function unlessTheFrameIsGone(error: Error) {
  if (!/Session with given id not found|The tab closed/.test(error.message)) throw error;
}

const LONGER_THAN_WHAT_WAITS_INSIDE_MS = IS_STUCK_MS + 10_000;

async function soon<T>(what: Promise<T>, why: () => string): Promise<T> {
  let late: ReturnType<typeof setTimeout> | undefined;
  const never = new Promise<never>((_, reject) => (late = setTimeout(() => reject(new Error(why())), LONGER_THAN_WHAT_WAITS_INSIDE_MS)));
  return Promise.race([what, never]).finally(() => clearTimeout(late));
}

async function until<T>(what: string, look: () => Promise<T>): Promise<T> {
  const end = Date.now() + IS_STUCK_MS;
  for (;;) {
    const seen = await look();
    if (seen) return seen;
    if (Date.now() > end) throw new Error(`This never came: ${what}\nLast: ${JSON.stringify(seen)}`);
    await new Promise((resolve) => setTimeout(resolve, 20));
  }
}

export async function launch(): Promise<{ tab(): Promise<Tab>; closeTabs(): Promise<void>; close(): Promise<void> }> {
  const profile = await temporary("meh-chrome-");
  const chrome: ChildProcess = spawn(
    CHROME,
    ["--headless=new", "--remote-debugging-port=0", `--user-data-dir=${profile.path}`, "--no-first-run", "--password-store=basic", "--disable-gpu", DRAWS_3D_WITHOUT_A_GPU, HAS_A_MOUSE, DRAWS_WITH_THE_SCREEN_OFF, KEEPS_TABS_BEHIND_AS_FAST, SCROLLBARS_TAKE_ROOM, LEAVES_THE_KEYCHAIN_ALONE, LEAVES_GOOGLES_UPDATER_ALONE, "--disable-background-networking", "--proxy-server=direct://", "about:blank"],
    { stdio: ["ignore", "ignore", "pipe"], detached: true, env: { ...process.env, TMPDIR: profile.path } },
  );
  profile.usedBy(chrome);
  let late: ReturnType<typeof setTimeout> | undefined;
  const address = await new Promise<string>((resolve, reject) => {
    let said = "";
    const failed = () => reject(new Error(`Chrome didn't start: ${said}`));
    late = setTimeout(failed, IS_STUCK_MS);
    chrome.stderr!.on("data", (data) => {
      said += data;
      const found = /DevTools listening on (ws:\S+)/.exec(said);
      if (found) resolve(found[1]!);
    });
    chrome.on("error", reject);
    chrome.on("close", failed);
  }).finally(() => clearTimeout(late)).catch(async (error) => {
    await profile.remove();
    throw error;
  });
  letGoOf(chrome.stderr as Socket);
  if (isOnAMac) keepsTheMacAwakeWith(chrome);
  const { host } = new URL(address);
  const open = new Set<Tab>();
  return {
    async tab() {
      const response = await fetch(`http://${host}/json/new?about:blank`, { method: "PUT" });
      const tab = await Tab.open(((await response.json()) as { webSocketDebuggerUrl: string }).webSocketDebuggerUrl);
      open.add(tab);
      return tab;
    },
    async closeTabs() {
      await Promise.all([...open].map((tab) => tab.close()));
      open.clear();
    },
    close: () => profile.remove(),
  };
}
