// Just enough of the DevTools protocol to drive a real Chrome, with nothing to install.

import { type ChildProcess, spawn } from "node:child_process";
import { mkdtemp, rm, writeFile } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join } from "node:path";

type Reply = { result: any } | { error: { message: string } };

export class Tab {
  #socket: WebSocket;
  #next = 1;
  #waiting = new Map<number, (reply: Reply) => void>();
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
        // A frame can be gone again before it's ready. Anything else would show up in the test.
        this.#prepare(message.params.sessionId).catch((error: Error) => {
          if (!/Session with given id not found/.test(error.message)) throw error;
        });
      }
    };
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

  /** Runs before anything else in every frame, whichever process Chrome puts it in. */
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
    const id = this.#next++;
    const reply = new Promise<Reply>((resolve) => this.#waiting.set(id, resolve));
    this.#socket.send(JSON.stringify({ id, method, params, sessionId }));
    const got = await reply;
    if ("error" in got) throw new Error(`${method}: ${got.error.message}`);
    return got.result;
  }

  /** Runs in the page, as the host's `evaluate_script` does. */
  async run<T = any>(code: string): Promise<T> {
    const { result, exceptionDetails } = await this.send("Runtime.evaluate", {
      expression: `(async () => { ${code} })()`, awaitPromise: true, returnByValue: true, userGesture: false,
    });
    if (exceptionDetails) throw new Error(exceptionDetails.exception?.description ?? exceptionDetails.text);
    return result.value;
  }

  /** Waits until the code returns something true, and gives it back. */
  async until<T = any>(code: string, ms = 5000): Promise<T> {
    const end = Date.now() + ms;
    for (;;) {
      const value = await this.run<T>(code);
      if (value) return value;
      if (Date.now() > end) throw new Error(`Never became true: ${code}`);
      await sleep(50);
    }
  }

  async size(width: number, height: number) {
    await this.send("Emulation.setDeviceMetricsOverride", { width, height, deviceScaleFactor: 1, mobile: false });
  }

  async click(x: number, y: number) {
    for (const type of ["mousePressed", "mouseReleased"]) {
      await this.send("Input.dispatchMouseEvent", { type, x, y, button: "left", clickCount: 1 });
    }
  }

  async key(key: string) {
    await this.send("Input.dispatchKeyEvent", { type: "keyDown", key, text: key.length === 1 ? key : undefined });
    await this.send("Input.dispatchKeyEvent", { type: "keyUp", key });
  }

  async screenshot(path: string) {
    const { data } = await this.send("Page.captureScreenshot", { format: "png" });
    await writeFile(path, Buffer.from(data, "base64"));
  }
}

export const sleep = (ms: number) => new Promise((resolve) => setTimeout(resolve, ms));

export async function launch(): Promise<{ tab(): Promise<Tab>; close(): Promise<void> }> {
  const profile = await mkdtemp(join(tmpdir(), "meh-chrome-"));
  const chrome: ChildProcess = spawn(
    process.env.CHROME ?? "google-chrome",
    ["--headless=new", "--remote-debugging-port=0", `--user-data-dir=${profile}`, "--no-first-run", "--disable-gpu", "--hide-scrollbars", "--disable-background-networking", "--proxy-server=direct://", "about:blank"],
    { stdio: ["ignore", "ignore", "pipe"] },
  );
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
  });
  const { host } = new URL(address);
  return {
    async tab() {
      const response = await fetch(`http://${host}/json/new?about:blank`, { method: "PUT" });
      return Tab.open(((await response.json()) as { webSocketDebuggerUrl: string }).webSocketDebuggerUrl);
    },
    async close() {
      const gone = new Promise((resolve) => chrome.once("exit", resolve));
      chrome.kill();
      await gone;
      await rm(profile, { recursive: true, force: true, maxRetries: 5, retryDelay: 200 });
    },
  };
}
