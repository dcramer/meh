import type { Theme, ViewHears } from "../proto.ts";
import { LARGEST_KEPT, LONGEST_MESSAGE } from "./limits.ts";

type Json = unknown;
type Opens = { at?: Json; replace?: boolean; thread?: string; link?: string };
type Shown = { at?: Json; data: Json; threads?: Json; theme: Theme };
type Call = { yes(result: Json): void; no(why: Error): void };
type Pressed = "pointer" | "mouse" | "key" | null;

const DRAGS_AFTER = 10;
const LASTS_MS = 500;
const CLICKS_WITHIN_MS = 1000;
const KEEPS_EVERY_MS = 100;
const HELD_KEYS = /^(?:Shift|Control|Alt|Meta|CapsLock)$/;
const OF_THE_PAGE = /^(?:[acvxyz]|Insert|Delete|Backspace|Home|End|Arrow.+)$/i;
const TOLD_WHEN_UP = /^(?:Escape|i|Control|Meta)$/i;

const { apply } = Reflect;
const { stringify, parse } = JSON;
const { create, freeze, defineProperty, getOwnPropertyDescriptor } = Object;
const { exec } = RegExp.prototype;
const { preventDefault } = Event.prototype;
const Later = Promise;
const Wrong = Error;
const later = setTimeout;

const reads = <Of, Name extends keyof Of>(its: { prototype: Of }, name: Name): ((from: Of) => Of[Name]) => {
  const { get } = getOwnPropertyDescriptor(its.prototype, name)!;
  return (from) => apply(get!, from, []);
};
const is = (what: RegExp, text: string) => apply(exec, what, [text]) !== null;
const dataOf = reads(MessageEvent, "data");
const xOf = reads(MouseEvent, "screenX");
const yOf = reads(MouseEvent, "screenY");
const isFirst = reads(PointerEvent, "isPrimary");
const detailOf = reads(UIEvent, "detail");
const isDone = reads(Event, "defaultPrevented");
const keyOf = reads(KeyboardEvent, "key");
const isRepeated = reads(KeyboardEvent, "repeat");
const isComposing = reads(KeyboardEvent, "isComposing");
const [ctrlOf, metaOf, altOf, shiftOf] = [reads(KeyboardEvent, "ctrlKey"), reads(KeyboardEvent, "metaKey"), reads(KeyboardEvent, "altKey"), reads(KeyboardEvent, "shiftKey")];
const now = performance.now.bind(performance);
const complains = console.error.bind(console);
const root = document.documentElement;
const { style: styleOfRoot } = root;
const setsStyle = styleOfRoot.setProperty.bind(styleOfRoot);
const activeOf = reads(Document, "activeElement");

const { port1: port, port2: theirs } = new MessageChannel();
const post = port.postMessage.bind(port);
const field = (name: string, value: Json) => {
  const text = stringify(value) as string | undefined;
  return text === undefined ? "" : `,"${name}":${text}`;
};
parent.postMessage({ view: 1 }, "*", [theirs]);

const waiting: Record<number, Call> = create(null);
let calls = 0;
let by: Pressed = null;
let [startX, startY, upAt, mayUntil] = [0, 0, 0, 0];
let [isUp, isDrag, isOver, isUsed] = [false, false, false, false];

const begins = (what: Pressed) => {
  by = what;
  isUp = isDrag = isOver = isUsed = false;
  mayUntil = 0;
};
const beginsAt = (what: Pressed, event: MouseEvent) => {
  begins(what);
  startX = xOf(event);
  startY = yOf(event);
};
const lets = () => {
  if (!isUsed) mayUntil = now() + LASTS_MS;
};
const isRecent = () => !isUp || now() - upAt < CLICKS_WITHIN_MS;
const on = <Name extends keyof WindowEventMap>(name: Name, does: (event: WindowEventMap[Name]) => void, capture = true) =>
  addEventListener(name, (event) => event.isTrusted && does(event), { capture, passive: capture });
const moves = (event: MouseEvent) => {
  if (by === null || by === "key" || isUp) return;
  const x = xOf(event) - startX;
  const y = yOf(event) - startY;
  if (x * x + y * y > DRAGS_AFTER * DRAGS_AFTER) isDrag = true;
};
const lifts = (event: MouseEvent) => {
  moves(event);
  if (isUp) return;
  isUp = true;
  upAt = now();
};

on("pointerdown", (event) => {
  if (isFirst(event)) {
    beginsAt("pointer", event);
    post('{"call":"pressed"}');
  } else isDrag = true;
});
on("mousedown", (event) => {
  if (by !== "pointer" || !isRecent()) beginsAt("mouse", event);
});
on("pointermove", moves);
on("pointerup", lifts);
on("mouseup", lifts);
on("pointercancel", () => begins(null));
on("keydown", (event) => {
  if (isRepeated(event)) return;
  begins("key");
  isUp = true;
  upAt = now();
  lets();
});
on("keyup", (event) => {
  if (by === "key") upAt = now();
  const key = keyOf(event);
  if (is(TOLD_WHEN_UP, key)) post(`{"call":"released"${field("key", key)}}`);
});
on("click", (event) => {
  if (by === null || !isUp || isDrag || isOver || !isRecent()) return;
  if (by === "pointer" && detailOf(event) === 0) return;
  isOver = true;
  lets();
});

const isTyping = () => {
  const field = activeOf(document);
  return field instanceof HTMLInputElement || field instanceof HTMLTextAreaElement || (field instanceof HTMLElement && field.isContentEditable);
};
on(
  "keydown",
  (event) => {
    const key = keyOf(event);
    if (isDone(event) || isComposing(event) || is(HELD_KEYS, key)) return;
    const ctrl = ctrlOf(event);
    const meta = metaOf(event);
    const alt = altOf(event);
    const shift = shiftOf(event);
    const isShortcut = ctrl || meta || (alt && !isTyping());
    const isOne = isShortcut ? alt || !is(OF_THE_PAGE, key) : key === "Escape" || key === "F11";
    if (!isOne) return;
    apply(preventDefault, event, []);
    post(`{"call":"key"${field("key", key)},"ctrl":${ctrl},"meta":${meta},"alt":${alt},"shift":${shift}}`);
  },
  false,
);

const takes = () => {
  const may = !isUsed && now() < mayUntil;
  if (may) isUsed = true;
  return may;
};
const asks = (call: string, needsATap: boolean, says: () => string): Promise<Json> =>
  new Later((yes, no) => {
    const refuses = (why: string) => {
      complains(`meh.${call}: ${why}`);
      no(new Wrong(why));
    };
    const id = ++calls;
    let said: string;
    try {
      said = `{"call":"${call}","id":${id}${says()}}`;
    } catch (error) {
      return refuses(`${error}`);
    }
    if (said.length > LONGEST_MESSAGE) return refuses("That's too big");
    if (needsATap && !takes()) return refuses("It needs a tap");
    keepsNow();
    waiting[id] = { yes, no: (why) => refuses(why.message) };
    post(said);
  });

let kept: string | undefined;
let [isKept, isResting] = [true, false];
const its = document.querySelector<HTMLMetaElement>('meta[name="meh-kept"]');
if (its) {
  kept = its.content;
  its.remove();
}
const keepsNow = () => {
  if (isKept) return;
  isKept = true;
  post(kept === undefined ? '{"call":"keep"}' : `{"call":"keep","value":${kept}}`);
};
const keeps = () => {
  if (isResting) return;
  keepsNow();
  isResting = true;
  later(() => {
    isResting = false;
    if (!isKept) keeps();
  }, KEEPS_EVERY_MS);
};

const leads = ({ at, replace, thread, link }: Opens) => {
  if (thread !== undefined) return `"to":"thread"${field("thread", thread)}`;
  if (link !== undefined) return `"to":"link"${field("link", link)}`;
  return `"to":"at"${field("at", at)},"replace":${replace === true}`;
};

let theme = (root.dataset["theme"] ?? "dark") as Theme;
let draws: ((now: Shown) => void) | null = null;
let last: Omit<Shown, "theme"> | null = null;
const shows = () => {
  if (draws && last) draws({ ...last, theme });
};

const hears = (it: ViewHears) => {
  switch (it.tell) {
    case "draws": {
      const { tell: _, ...rest } = it;
      last = rest;
      return shows();
    }
    case "looks":
      theme = it.theme;
      root.dataset["theme"] = theme;
      setsStyle("color-scheme", theme);
      for (const name in it.style) setsStyle(name, it.style[name]!);
      return shows();
    case "answers":
    case "fails": {
      const call = waiting[it.id];
      if (!call) return;
      delete waiting[it.id];
      return it.tell === "answers" ? call.yes(it.result) : call.no(new Wrong(it.why));
    }
  }
};
port.onmessage = (event) => {
  const said = dataOf(event);
  later(() => hears(parse(said)), 0);
};

const meh = freeze({
  draws(does: (now: Shown) => void) {
    draws = does;
    shows();
  },
  open: (it: Opens) => asks("open", true, () => `,"leads":{${leads(it)}}`),
  act: (does: string, { about, confirm }: { about?: Json; confirm?: string } = {}) =>
    asks("act", true, () => field("does", does) + field("about", about) + (confirm ? field("confirm", confirm) : "")),
  details: (thread: string) => asks("details", false, () => field("thread", thread)),
  keep(value: Json) {
    const text = stringify(value) as string | undefined;
    if (text !== undefined && text.length > LARGEST_KEPT) throw new Wrong("meh.keep: It can have 4 KB at most");
    if (text === kept) return;
    kept = text;
    isKept = false;
    keeps();
  },
  get kept() {
    return kept === undefined ? undefined : parse(kept);
  },
});
defineProperty(window, "meh", { value: meh });
