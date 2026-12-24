const LONGEST_SOON_MS = 500;
export const IS_STUCK_MS = 60_000;

type Waiting = { what: string; ms: number };
type Given = { asksIfAtRest?: number; isAtRest?: number; steps?: number };

declare global {
  interface Window {
    atRest(): Promise<void>;
    waitingFor(): Waiting[];
  }
}

function watch(longestSoon: number, isStuck: number) {
  if (Object.hasOwn(window, "atRest")) return;
  const waiting = new Map<string, Waiting>();
  const loaded = new WeakSet<EventTarget>();
  const answers = new Map<number, (steps: number) => void>();
  const real = { setTimeout: window.setTimeout.bind(window), setInterval: window.setInterval.bind(window), clearInterval: window.clearInterval.bind(window), requestAnimationFrame: window.requestAnimationFrame.bind(window) };
  let steps = 0;
  let asked = 0;

  const later = (begin: "setTimeout" | "setInterval" | "requestAnimationFrame" | "requestIdleCallback", end: string, repeats = false) => {
    const its = window as unknown as Record<string, (...given: any[]) => any>;
    const [begins, ends] = [its[begin]!.bind(window), its[end]!.bind(window)];
    const isTimer = begin === "setTimeout" || begin === "setInterval";
    its[begin] = (run: (...given: unknown[]) => unknown, ...rest: unknown[]) => {
      const id = begins((...given: unknown[]) => {
        steps++;
        if (!repeats) waiting.delete(begin + id);
        return run(...given);
      }, ...rest);
      waiting.set(begin + id, { what: begin, ms: isTimer ? Number(rest[0] ?? 0) : 0 });
      return id;
    };
    its[end] = (id: number) => {
      waiting.delete(begin + id);
      ends(id);
    };
  };
  later("setTimeout", "clearTimeout");
  later("setInterval", "clearInterval", true);
  later("requestAnimationFrame", "cancelAnimationFrame");
  later("requestIdleCallback", "cancelIdleCallback");

  const fetches = window.fetch.bind(window);
  let asking = 0;
  window.fetch = async (...given) => {
    const id = `fetch${++asking}`;
    waiting.set(id, { what: "fetch", ms: 0 });
    try {
      return await fetches(...given);
    } finally {
      steps++;
      waiting.delete(id);
    }
  };

  const decodes = HTMLImageElement.prototype.decode;
  HTMLImageElement.prototype.decode = async function () {
    const id = `decode${++asking}`;
    waiting.set(id, { what: "decode", ms: 0 });
    try {
      return await decodes.call(this);
    } finally {
      steps++;
      waiting.delete(id);
    }
  };

  const sends = XMLHttpRequest.prototype.send;
  XMLHttpRequest.prototype.send = function (...given) {
    const id = `request${++asking}`;
    waiting.set(id, { what: "request", ms: 0 });
    this.addEventListener("loadend", () => {
      steps++;
      waiting.delete(id);
    });
    return sends.apply(this, given);
  };

  window.ResizeObserver = class extends ResizeObserver {
    constructor(run: ResizeObserverCallback) {
      super((...given) => (steps++, run(...given)));
    }
  };
  window.IntersectionObserver = class extends IntersectionObserver {
    constructor(run: IntersectionObserverCallback, options?: IntersectionObserverInit) {
      super((...given) => (steps++, run(...given)), options);
    }
  };

  window.addEventListener("scroll", () => steps++, true);
  document.addEventListener("load", ({ target }) => {
    steps++;
    if (target) loaded.add(target);
  }, true);
  document.addEventListener("error", () => steps++, true);
  window.addEventListener("message", (event) => {
    const { asksIfAtRest, isAtRest, steps: its } = (event.data ?? {}) as Given;
    if (asksIfAtRest) void window.atRest().then(() => event.source!.postMessage({ isAtRest: asksIfAtRest, steps }, { targetOrigin: "*" }));
    else if (isAtRest) answers.get(isAtRest)?.(its!);
    else return void steps++;
    event.stopImmediatePropagation();
  });

  const frames = () => [...document.querySelectorAll("iframe")];
  const stepsIn = (frame: HTMLIFrameElement) => new Promise<number>((resolve) => {
    const ask = ++asked;
    const answer = (its: number) => {
      real.clearInterval(isGone);
      frame.removeEventListener("load", isElsewhere);
      answers.delete(ask);
      resolve(its);
    };
    const isElsewhere = () => answer(0);
    const isGone = real.setInterval(() => frame.isConnected || answer(0), 50);
    frame.addEventListener("load", isElsewhere);
    answers.set(ask, answer);
    frame.contentWindow!.postMessage({ asksIfAtRest: ask }, "*");
  });
  const drawn = async () => {
    for (let n = 0; n < 2; n++) await new Promise(real.requestAnimationFrame);
    await new Promise((resolve) => real.setTimeout(resolve));
  };
  const everyStep = async () => {
    let all = 0;
    for (const frame of frames()) all += loaded.has(frame) ? await stepsIn(frame) : 0;
    return all + steps;
  };
  const moving = new Set<Animation>();
  const ends = (animation: Animation) => animation.playState === "running" && animation.effect?.getComputedTiming().endTime !== Infinity;
  const isMoving = () => {
    for (const animation of document.getAnimations()) {
      if (moving.has(animation) || !ends(animation)) continue;
      moving.add(animation);
      const isOver = () => {
        steps++;
        moving.delete(animation);
      };
      animation.finished.then(isOver, isOver);
    }
    return [...moving].some(({ playState }) => playState === "running" || playState === "finished");
  };
  const isInView = (image: HTMLImageElement) => {
    const { width, height, top, bottom } = image.getBoundingClientRect();
    return width > 0 && height > 0 && bottom > 0 && top < innerHeight;
  };
  const unheard = new WeakSet<HTMLImageElement>();
  const isLoading = (image: HTMLImageElement) => {
    if (image.complete || (image.loading === "lazy" && !isInView(image))) return unheard.has(image);
    if (!unheard.has(image)) {
      unheard.add(image);
      for (const end of ["load", "error"]) image.addEventListener(end, () => unheard.delete(image), { once: true });
    }
    return true;
  };
  const isBusy = () => window.waitingFor().some(({ ms }) => ms <= longestSoon) || isMoving() || [...document.images].filter(isLoading).length > 0 || frames().some((frame) => !loaded.has(frame));

  window.waitingFor = () => [...waiting.values()];
  window.atRest = () => new Promise((resolve, reject) => {
    const stuck = () => reject(new Error(`The page never came to rest. It waits for ${JSON.stringify(window.waitingFor())}, and has ${frames().length} frames.`));
    real.setTimeout(stuck, isStuck);
    const settle = async () => {
      for (let before = -1; ;) {
        const now = await everyStep();
        const waits = isBusy();
        if (now === before && !waits) return;
        before = now;
        await drawn();
      }
    };
    settle().then(resolve, reject);
  });
}

export const WATCH = `(${watch})(${LONGEST_SOON_MS}, ${IS_STUCK_MS})`;
export const atRest = "await atRest();";
