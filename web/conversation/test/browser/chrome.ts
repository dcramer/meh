import { type ChildProcess, spawn } from "node:child_process";
import { writeFile } from "node:fs/promises";
import { temporary } from "./temporary.ts";

type Point = { x: number; y: number };
type Reply = { result: any } | { error: { message: string } };

export class Tab {
  #socket: WebSocket;
  #next = 1;
  #waiting = new Map<number, (reply: Reply) => void>();
  #closed: Promise<void>;
  readonly errors: string[] = [];
  readonly requests: string[] = [];

  private constructor(socket: WebSocket) {
    this.#socket = socket;
    socket.onmessage = ({ data }) => {
      const message = JSON.parse(data);
      if (message.id) {
        this.#waiting.get(message.id)?.(message);
        this.#waiting.delete(message.id);
      } else if (message.method === "Runtime.exceptionThrown") {
        this.errors.push(message.params.exceptionDetails.exception?.description ?? message.params.exceptionDetails.text);
      } else if (message.method === "Network.requestWillBeSent") {
        this.requests.push(message.params.request.url);
      } else if (message.method === "Target.attachedToTarget") {
        this.#frames.add(message.params.sessionId);
        this.#prepare(message.params.sessionId).catch(unlessTheFrameIsGone);
      } else if (message.method === "Target.detachedFromTarget") {
        this.#frames.delete(message.params.sessionId);
      }
    };
    this.#closed = new Promise((resolve) => (socket.onclose = () => {
      for (const answer of this.#waiting.values()) answer({ error: { message: "The tab closed." } });
      this.#waiting.clear();
      resolve();
    }));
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

  async inject(source: string) {
    this.#everywhere.push(source);
    await this.send("Page.addScriptToEvaluateOnNewDocument", { source });
    await this.send("Target.setAutoAttach", { autoAttach: true, waitForDebuggerOnStart: true, flatten: true });
  }

  async #prepare(sessionId: string) {
    await this.send("Page.enable", {}, sessionId);
    for (const source of this.#everywhere) {
      await this.send("Page.addScriptToEvaluateOnNewDocument", { source, runImmediately: true }, sessionId);
    }
    await this.send("Runtime.runIfWaitingForDebugger", {}, sessionId);
  }

  async send(method: string, params: object = {}, sessionId?: string): Promise<any> {
    if (this.#socket.readyState !== WebSocket.OPEN) throw new Error(`${method}: The tab closed.`);
    const id = this.#next++;
    const reply = new Promise<Reply>((resolve) => this.#waiting.set(id, resolve));
    this.#socket.send(JSON.stringify({ id, method, params, sessionId }));
    const got = await reply;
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

  until<T = any>(code: string, ms = 5000): Promise<T> {
    return this.#until(code, ms, () => this.run<T>(code));
  }

  untilInFrame<T = any>(code: string, ms = 5000): Promise<T> {
    return this.#until(code, ms, async () => (this.#frames.size ? this.inFrame<T>(code) : null));
  }

  async #until<T>(code: string, ms: number, look: () => Promise<T | null>): Promise<T> {
    const end = Date.now() + ms;
    for (;;) {
      const value = await look();
      if (value) return value;
      if (Date.now() > end) throw new Error(`Never became true: ${code}`);
      await sleep(50);
    }
  }

  async size(width: number, height: number) {
    await this.send("Emulation.setDeviceMetricsOverride", { width, height, deviceScaleFactor: 1, mobile: false });
  }

  async clickInFrame(button: string, ms = 5000) {
    const end = Date.now() + ms;
    for (;;) {
      const at = await this.#placeInFrame(button);
      await this.#mouse("mouseMoved", at);
      if (await this.#pointerIsOn(button)) {
        await this.#mouse("mousePressed", at);
        await this.#mouse("mouseReleased", at);
        return;
      }
      if (Date.now() > end) throw new Error(`The pointer never reached ${button} in the frame.`);
      await sleep(50);
    }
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
    const middle = `const r = document.querySelector(${JSON.stringify(button)}).getBoundingClientRect(); return { x: r.x + r.width / 2, y: r.y + r.height / 2 }`;
    const frame = await this.run<Point>("const r = document.querySelector('iframe').getBoundingClientRect(); return { x: r.x, y: r.y }");
    const inside = await this.run<Point>(middle, this.#onlyFrame);
    return { x: frame.x + inside.x, y: frame.y + inside.y };
  }

  #pointerIsOn(button: string): Promise<boolean> {
    return this.run(`return document.querySelector(${JSON.stringify(button)}).matches(":hover")`, this.#onlyFrame);
  }

  async #mouse(type: "mouseMoved" | "mousePressed" | "mouseReleased", { x, y }: Point) {
    const pressed = type === "mouseMoved" ? {} : { button: "left", clickCount: 1 };
    await this.send("Input.dispatchMouseEvent", { type, x, y, ...pressed });
  }

  async key(key: string) {
    await this.send("Input.dispatchKeyEvent", { type: "keyDown", key, text: key.length === 1 ? key : undefined });
    await this.send("Input.dispatchKeyEvent", { type: "keyUp", key });
  }

  async close() {
    this.#socket.send(JSON.stringify({ id: this.#next++, method: "Page.close" }));
    await this.#closed;
  }

  async screenshot(path: string) {
    const { data } = await this.send("Page.captureScreenshot", { format: "png" });
    await writeFile(path, Buffer.from(data, "base64"));
  }
}

function unlessTheFrameIsGone(error: Error) {
  if (!/Session with given id not found|The tab closed/.test(error.message)) throw error;
}

export const sleep = (ms: number) => new Promise((resolve) => setTimeout(resolve, ms));

export async function launch(): Promise<{ tab(): Promise<Tab>; close(): Promise<void> }> {
  const profile = await temporary("meh-chrome-");
  const chrome: ChildProcess = spawn(
    process.env.CHROME ?? "google-chrome",
    ["--headless=new", "--remote-debugging-port=0", `--user-data-dir=${profile.path}`, "--no-first-run", "--password-store=basic", "--disable-gpu", "--hide-scrollbars", "--disable-background-networking", "--proxy-server=direct://", "about:blank"],
    { stdio: ["ignore", "ignore", "pipe"], detached: true, env: { ...process.env, TMPDIR: profile.path } },
  );
  profile.usedBy(chrome);
  const address = await new Promise<string>((resolve, reject) => {
    let said = "";
    const late = setTimeout(() => reject(new Error(`Chrome didn't start: ${said}`)), 20_000);
    chrome.stderr!.on("data", (data) => {
      said += data;
      const found = /DevTools listening on (ws:\S+)/.exec(said);
      if (!found) return;
      clearTimeout(late);
      resolve(found[1]!);
    });
    chrome.on("error", reject);
  }).catch(async (error) => {
    await profile.remove();
    throw error;
  });
  const { host } = new URL(address);
  return {
    async tab() {
      const response = await fetch(`http://${host}/json/new?about:blank`, { method: "PUT" });
      return Tab.open(((await response.json()) as { webSocketDebuggerUrl: string }).webSocketDebuggerUrl);
    },
    close: () => profile.remove(),
  };
}
