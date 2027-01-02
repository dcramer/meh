import { Aloud } from "./aria-status.ts";
import { bringsWith, leaveAll, mediaComes } from "./media-loader.ts";
import { Asking } from "./prompt.ts";
import { Asks, WholeSteps } from "./request-cache.ts";
import type { Page, Posted } from "./bridge.ts";
import { type Block, spaceBlocks } from "./block-spacing.ts";
import { clock, stopClock } from "./clock.ts";
import { type Panel, drawWhole } from "./cards/card.ts";
import { Find, type Landed } from "./find.ts";
import { FindBar } from "./find-bar.ts";
import { Frames } from "./cards/iframe-registry.ts";
import { el, icon } from "./dom.ts";
import { GoingBox } from "./active-work.ts";
import { HeldLine } from "./paused-banner.ts";
import { CLEARS_THOUGHT, CLEARS_TROUBLE } from "./live-status.ts";
import { Log } from "./log.ts";
import { type Picture, withItsOwn } from "./items.ts";
import type { ViewContext } from "./item-view.ts";
import { messageNear } from "./message-view.ts";
import { cancelActiveImageAnnotator, isImageAnnotating, setImageAnnotateChangeListener } from "./replies/image.ts";
import { registeredSelectionTarget, registeredTargetAt } from "./replies/targets.ts";
import { AutomationFindings } from "./automation-findings-view.ts";
import { AwaitedSignIns } from "./awaited-sign-in-view.ts";
import { Permissions } from "./permission-view.ts";
import { onSystemMotion } from "./motion.ts";
import { openAround } from "./markdown-view.ts";
import { showDiffHere } from "./step-view.ts";
import { showWholeParts } from "./step-output.ts";
import { setThreadTitles } from "./links.ts";
import { setComputer } from "./remote-host.ts";
import { ContextMenu } from "./context-menu.ts";
import { redrawsWith, setExpired, setThread, triesAgain } from "./media-store.ts";
import type { Absent, AppReply, AutomationFindingRow, AwaitedSignInRow, BlockRef, Call, ConversationView, Event, GalleryEntry, GalleryItem, Held, Host, Id, Look, Names, Made, PermissionRow, Place, ScreenRef, Sending, SubthreadNow, Summary, Tell, Widget } from "./proto.ts";
import { lineWith, pointOut } from "./search-highlight.ts";
import { PullToRefresh } from "./pull-to-refresh.ts";
import { Scroll } from "./scroll.ts";
import { SendingView, goesInTray, inTray } from "./pending-messages.ts";
import { Silence } from "./ack-timeout.ts";
import { type Does, Tray } from "./tray.ts";
import { type Queued, type Spot, Turns } from "./turns.ts";
import { Conversation } from "./view.ts";
import { areHere, comesFromHere, tellsWhenDrawn } from "./image-loader.ts";
import { Viewer, drawWholeGallery } from "./viewer.ts";
import type { Stage } from "./viewer/stage.ts";
import { Waits } from "./wait-list.ts";
import { type Mood, agentName, whyNotGoing } from "./formatters.ts";
import { wear } from "./apply-theme.ts";
import { MermaidRenderer } from "./mermaid/renderer.ts";
import type { MermaidContext } from "./mermaid/view.ts";

declare global {
  interface Window {
    ipc?: { postMessage(message: string): void };
    meh: Page;
  }
}

const ASK_AGAIN_MS = 3000;
const MINUTES_CHANGE_MS = 10_000;
const LINE_GAP_PX = 8;
const OLDER_MARGIN_PX = 1600;

let token: string | null = null;
let thread: Id | null = null;
let look: Look = { isDark: true, colours: {} };
let host: Host = { platform: "desktop", runsPages: true };
let names: Names = { devices: {}, profiles: {}, models: {} };
let summary: Summary | null = null;
let log = new Log();
let turns = new Turns();
let sending: Sending[] = [];
let made: { of: Id; all: Made[] } | null = null;
let screens: { of: Id; open: ScreenRef[] } | null = null;
let subthreads: { of: Id; now: Record<Id, SubthreadNow> } | null = null;
let permissions: { of: Id; rows: PermissionRow[] } | null = null;
let awaitedSignIns: { of: Id; rows: AwaitedSignInRow[] } | null = null;
let automationFindings: { of: Id; rows: AutomationFindingRow[] } | null = null;
let held: { of: Id; now: Held | null } | null = null;
let absent: { of: Id; now: Absent | null } | null = null;
let hasLanded = false;
let toldClosable = false;
let inStrip = false;
let askHost: HTMLElement | null = null;
let savedScroll: { following: boolean; place: Place | null; top: number } | null = null;
let reportedStripHeight = 0;
let viewMode: ConversationView = "transcript";
let wantedView: ConversationView = "transcript";

const post = (message: Posted) => window.ipc?.postMessage(JSON.stringify(message));
const send = (call: Call) => {
  if (!token || !thread) return;
  if (!panel.hasPanel && "inTab" in call) {
    const { inTab: _, ...rest } = call;
    post({ token, thread, ...rest });
    return;
  }
  post({ token, thread, ...call });
};

const broke = (error: unknown) => {
  const { name, message, stack = "" } = error instanceof Error ? error : { name: "Error", message: String(error) };
  send({ call: "broke", kind: name, error: message, stack });
};
addEventListener("error", (event) => {
  if (!event.error && event.message.startsWith("ResizeObserver loop")) return;
  broke(event.error ?? event.message);
});
addEventListener("unhandledrejection", (event) => broke(event.reason));

let calls = 0;
const waiting = new Map<number, (reply: AppReply) => void>();
const addresses = new Map<number, (address: string | null) => void>();

const requestFrame = (of: Parameters<Frames["around"]["frame"]>[0]) => {
  const id = ++calls;
  return {
    address: new Promise<string | null>((resolve) => {
      addresses.set(id, resolve);
      send({ call: "frame", id, of });
    }),
    leave() {
      addresses.get(id)?.(null);
      addresses.delete(id);
      send({ call: "leaveFrame", id });
    },
  };
};

const frames = new Frames({
  get look() {
    return look;
  },
  get host() {
    return host;
  },
  frame: requestFrame,
  callApp: (block, method, params) =>
    new Promise((resolve) => {
      const id = ++calls;
      waiting.set(id, resolve);
      send({ call: "app", id, block, method, params });
    }),
  openLink: (url) => send({ call: "openLink", url }),
  openWhole,
});

const mermaidRenderer = new MermaidRenderer({
  get look() {
    return look;
  },
  frame: requestFrame,
});

function openWhole({ seq, index }: BlockRef, inTab = false) {
  send({ call: "openPanel", name: "attachment", detail: `${seq}/${index}`, ...(inTab && { inTab: true }) });
}

function openGallery(items: GalleryItem[], at: number, inTab = false) {
  send({ call: "openGallery", items, at, ...(inTab && { inTab: true }) });
}

function asPicture({ at, block, path }: GalleryEntry, index: number): Picture {
  return { block, ref: at, key: path ?? `${at.seq}/${at.index}/${index}`, by: "", ...(path && { path }) };
}

const panel: Panel = {
  get hasPanel() {
    return host.platform === "desktop";
  },
  openWhole,
  openGallery,
};
let wholeStage: Stage | null = null;
function showAlone(node: HTMLElement) {
  for (const child of [...document.body.children]) {
    if (!child.classList.contains("mermaid-worker")) child.remove();
  }
  document.body.append(node);
}
const menu = new ContextMenu(send, tellClosable, () => host.platform !== "mobile");
const viewer = new Viewer(send, panel, () => {
  if (!viewer.open) menu.close();
  tellClosable();
});
const mermaidContext: MermaidContext = {
  renderer: mermaidRenderer,
  openDiagram: (diagram, from) => viewer.lookDiagram(diagram, from),
};
setImageAnnotateChangeListener(tellClosable);
const opened = new Set<string>();
const pickedWidgets = new Map<string, number>();
const widgets = new Map<number, Widget>();
let closePicker: (() => void) | null = null;
function openPicker(close: () => void): () => void {
  if (closePicker && closePicker !== close) closePicker();
  closePicker = close;
  tellClosable();
  return () => {
    if (closePicker !== close) return;
    closePicker = null;
    tellClosable();
  };
}
const wholeSteps = new WholeSteps((seq) => send({ call: "needStep", seq }));
const wholeTurns = new Asks<true>((seq) => send({ call: "needTurn", seq }));
const mood: Mood = { trouble: "", thought: "", isAway: false, cutOff: null };
let answered: Id | null = null;
const answer = (call: Call) => {
  if (call.call === "answer") answered = call.question;
  if (call.call === "giveSecret") answered = call.request;
  send(call);
};
const asking = new Asking(answer, panel, () => bringQuestion(), () => {
  tellClosable();
  if (inStrip) {
    syncStrip();
    if (asking.question?.isWarning) {
      const { warning } = asking.question;
      warning.scrollIntoView({ block: "nearest" });
      requestAnimationFrame(() => {
        if (inStrip && asking.question?.isWarning) warning.scrollIntoView({ block: "nearest" });
      });
    }
  } else if (asking.question?.isWarning) bringQuestion(asking.question.warning);
});
const context: ViewContext = {
  send,
  frames,
  mermaid: mermaidContext,
  wholeSteps,
  wholeTurns,
  asking,
  opened,
  pickedWidgets,
  openPicker,
  mood,
  get hasPanel() {
    return host.platform === "desktop";
  },
  get names() {
    return names;
  },
  get profile() {
    return summary?.profile ?? "";
  },
  get agent() {
    return agentName(names, summary?.profile ?? "");
  },
  get view() {
    return viewMode;
  },
  keep: (node, change, isGrowing) => scroll.keep(node, change, isGrowing),
  reading: (node) => scroll.isReading(node),
  openWhole,
  openGallery,
  look: (pictures, at, from) => viewer.look(pictures, at, from),
  jumpTo: (seq, words) => {
    find.yieldTo(seq);
    wanted = { seq, words, isReply: true };
    goToWanted();
  },
};
const conversation = new Conversation(context);
const onItsWay = new SendingView(context, () => spaceAfterLog());

const permissionsWithoutNote = new Permissions(send);
const permissionsInStrip = new Permissions(send);
const awaitedWithoutNote = new AwaitedSignIns(send);
const awaitedInStrip = new AwaitedSignIns(send);
const findingsShelf = new AutomationFindings(send);
const waits = new Waits(context);
const heldLine = new HeldLine(send);
const startingLine = el("div", { class: "entry line starting", hidden: true }, el("span", { class: "mark" }, icon("running")), el("div", {}, "Starting."));
const going = new GoingBox(context);
const tray = new Tray(
  send,
  opensOrCloses,
  (on) => {
    send({ call: "queues", on });
    if (inStrip) syncStrip();
  },
  sendNow,
  () => host.platform !== "mobile",
);
const silence = new Silence(draw);
const aloud = new Aloud();
const catchingUp = el("div", { class: "entry line", hidden: true }, el("div", {}, "Catching up."));
const earlier = el("div", { class: "entry line", hidden: true }, el("div", { class: "on-its-way" }, "Loading."));
const outOfReach = el("div", { class: "entry line out-of-reach", hidden: true }, el("div"));
const afterLog: Block[] = [
  { el: permissionsWithoutNote.el, kind: "request" },
  { el: awaitedWithoutNote.el, kind: "request" },
  { el: findingsShelf.el, kind: "request" },
  { el: onItsWay.el, kind: "message" },
  { el: going.el, kind: "detail" },
  { el: waits.el, kind: "detail" },
  { el: heldLine.el, kind: "detail" },
  { el: startingLine, kind: "detail" },
  { el: catchingUp, kind: "detail" },
];
const column = el("main", {}, earlier, outOfReach, conversation.el, ...afterLog.map(({ el }) => el));
const latest = el("button", { class: "latest", hidden: true, onclick: () => scroll.toBottom() }, icon("down"), el("span"));
const fade = el("div", { class: "fade" });
const box = el("div", { class: "scroll" }, el("div", { class: "fade-top" }), column, fade);
box.tabIndex = -1;
const findBar = new FindBar({
  types: (words) => find.type(words),
  steps: (older) => find.step(older),
  closes: closeFind,
  searchesThreads: (words) => send({ call: "searchThreads", words: words.trim() }),
  presses: (key) => send({ call: "key", ...key }),
});
const stripInner = el("div", { class: "strip-inner" });
const strip = el("div", { class: "strip", hidden: true }, stripInner);
const root = document.documentElement;
const pullToRefresh = new PullToRefresh(box, () => host.platform === "mobile", () => send({ call: "refresh" }));
document.body.append(box, latest, findBar.el, pullToRefresh.el, tray.el, asking.line, menu.el, aloud.el);

const scroll = new Scroll(box, column, conversation.el, {
  first: () => conversation.first(),
  wayToUndrawn: () => conversation.wayTo(asking.card!.id),
  moved: () => {
    fill();
    showWays();
  },
  followed: () => showWays(),
});
const find = new Find({
  box,
  log: conversation.el,
  lastSeen() {
    if (scroll.following) return Infinity;
    const next = conversation.firstBelow(box.getBoundingClientRect().bottom - scroll.covered);
    return next ? (log.events.findLast((event) => event.at_ms < next.at)?.seq ?? 0) : Infinity;
  },
  land(seq, then) {
    wanted = { seq, words: [], land: then };
    goToWanted();
  },
  leave() {
    landing = null;
    if (wanted?.land) wanted = null;
  },
  openAround,
  goTo(node, offset) {
    scroll.goTo(node, offset);
    fill();
    showWays();
  },
  room() {
    const { top, bottom } = box.getBoundingClientRect();
    return { top: findBar.el.hidden ? top : findBar.el.getBoundingClientRect().bottom, bottom: bottom - scroll.covered };
  },
  ask: send,
  shows(finding) {
    if (host.platform === "mobile") send({ call: "finding", finding });
    else findBar.show(finding);
  },
});

function closeFind() {
  if (findBar.el.hidden) return find.close();
  const hadFocus = findBar.el.contains(document.activeElement);
  find.close();
  scroll.resize(() => root.toggleAttribute("data-finding", false));
  findBar.close();
  findBar.clear();
  if (hadFocus) box.focus({ preventScroll: true });
  tellClosable();
}

const MOST_NESTED_PARTS = 3;

function landOn(spot: Spot, isAway: boolean, isQuestion: boolean): Landed | null {
  const { item, step: id } = spot;
  if (!item) return isAway ? { parts: () => [{ node: conversation.reveal(spot) }], showWhole() {}, isAway } : null;
  const step = item.is === "steps" ? withItsOwn(item.steps).find((one) => one.id === id) : undefined;
  if (!step) {
    conversation.reveal(spot);
    const question = () => (isQuestion && conversation.drawn(item.key)?.querySelector("blockquote.asked")) || null;
    return {
      parts: () => partsOf(question() ?? conversation.drawn(item.key), "blockquote.asked"),
      showWhole() {
        const asked = question();
        if (asked) showWholeParts(asked);
      },
      isAway,
    };
  }
  showDiffHere(step, opened);
  conversation.reveal(spot);
  const row = () => conversation.drawn(item.key)?.querySelector(`[data-step="${CSS.escape(step.id)}"]`) ?? null;
  const output = () => row()?.querySelector(":scope > .output") ?? null;
  return {
    parts() {
      const [line, printed] = [row()?.querySelector(":scope > .step-line") ?? null, output()];
      if (step.action === "run" && printed) return [{ node: printed }];
      const isInLine = step.files?.length === 1 && !!line?.textContent.includes(step.files[0]!.path);
      return [...partsOf(line), ...partsOf(printed, isInLine ? ".edited" : undefined)];
    },
    showWhole() {
      for (let nested = 0; nested < MOST_NESTED_PARTS; nested++) {
        const printed = output();
        if (!printed || !showWholeParts(printed)) return;
      }
    },
    isAway,
  };
}

const partsOf = (node: Element | null, skips?: string) => (node ? [{ node, ...(skips && { skips }) }] : []);
bringsWith(send);
tellsWhenDrawn((was) => send({ call: "mediaDrawn", ...was }));
redrawsWith((change) => scroll.resize(change));
let inset = 0;
function cover(change: () => void) {
  scroll.resize(() => {
    change();
    scroll.covered = inset + tray.el.offsetHeight;
  });
  showWays();
}
new ResizeObserver(() => {
  if (inStrip) return reportStripHeight();
  cover(() => root.style.setProperty("--tray", `${tray.el.offsetHeight}px`));
}).observe(tray.el);
new ResizeObserver(() => {
  if (inStrip) reportStripHeight();
}).observe(strip);

function reportStripHeight() {
  if (!inStrip) return;
  let height = 0;
  if (!strip.hidden) {
    if (window.innerWidth <= 1) height = 120;
    else height = Math.ceil(Math.max(strip.getBoundingClientRect().height, strip.scrollHeight)) || 120;
  }
  if (height === reportedStripHeight) return;
  reportedStripHeight = height;
  send({ call: "strip", height });
}

const permissionRows = () => (permissions?.of === thread ? permissions.rows : []);
const awaitedSignInRows = () => (awaitedSignIns?.of === thread ? awaitedSignIns.rows : []);
const automationFindingRows = () => (automationFindings?.of === thread ? automationFindings.rows : []);

function syncStrip() {
  if (!inStrip) return;
  const card = asking.card?.el ?? null;
  for (const child of [...stripInner.children]) {
    if (child !== tray.el && child !== card && child !== permissionsInStrip.el && child !== awaitedInStrip.el) child.remove();
  }
  permissionsInStrip.update(permissionRows().filter(({ id, stage }) => stage === "waiting" && !turns.isPermissionOver(id)));
  awaitedInStrip.update(awaitedSignInRows());
  if (awaitedInStrip.el.parentElement !== stripInner) stripInner.prepend(awaitedInStrip.el);
  if (permissionsInStrip.el.parentElement !== stripInner) stripInner.prepend(permissionsInStrip.el);
  if (card && card.parentElement !== stripInner) {
    if (card.parentElement?.classList.contains("entry")) askHost = card.parentElement;
    stripInner.prepend(card);
  }
  if (tray.el.parentElement !== stripInner) stripInner.append(tray.el);
  strip.hidden = !card && permissionsInStrip.el.hidden && awaitedInStrip.el.hidden && tray.el.hidden;
  reportStripHeight();
}

function setStrip(on: boolean) {
  if (inStrip === on) return;
  if (on) {
    const place = scroll.place;
    savedScroll = { following: scroll.following, place, top: box.scrollTop };
    if (telling !== undefined) {
      clearTimeout(telling);
      telling = undefined;
      tellPlace(place);
    }
    scroll.paused = true;
    closeFind();
    menu.close();
    closePicker?.();
    if (viewer.open) viewer.close();
    inStrip = true;
    reportedStripHeight = -1;
    if (!strip.isConnected) latest.after(strip);
    root.toggleAttribute("data-strip", true);
    syncStrip();
    return;
  }
  inStrip = false;
  const hadPendingDraw = drawingHidden !== undefined;
  if (drawingHidden !== undefined) {
    clearTimeout(drawingHidden);
    drawingHidden = undefined;
  }
  const card = asking.card?.el ?? null;
  if (card && card.parentElement === stripInner) {
    const asked = (turns.question ?? turns.secret)?.item;
    const host = askHost?.isConnected ? askHost : (asked ? conversation.find(asked.key) : null);
    if (host) host.append(card);
    else card.remove();
  }
  askHost = null;
  latest.after(tray.el);
  strip.hidden = true;
  strip.remove();
  reportedStripHeight = 0;
  root.toggleAttribute("data-strip", false);
  root.style.setProperty("--tray", `${tray.el.offsetHeight}px`);
  scroll.covered = inset + tray.el.offsetHeight;
  scroll.paused = false;
  const saved = savedScroll;
  savedScroll = null;
  if (saved) {
    if (saved.following) {
      scroll.toBottom();
    } else {
      const node = saved.place && conversation.find(saved.place.key);
      if (node) scroll.goTo(node, saved.place!.offset);
      else if (saved.place && log.first > 1) openAt(saved.place);
      else {
        box.scrollTop = saved.top;
        scroll.settle();
      }
    }
  }
  if (hadPendingDraw) {
    drawNow();
  } else {
    fill();
    showWays();
    goToWanted();
  }
}

function startAtQuestion() {
  if (inStrip) return;
  const card = asking.card?.el;
  if (card && !scroll.wayTo(card)) scroll.startAt(card);
}

let room = 0;
let hadRoom = false;

function keepQuestion(card: HTMLElement) {
  const { room: now } = scroll;
  const hasRoom = card.offsetHeight <= now;
  const lostRoom = hadRoom && !hasRoom && now < room;
  [room, hadRoom] = [now, hasRoom];
  if (lostRoom && !card.contains(document.activeElement)) startAtQuestion();
}

function bringQuestion(part = asking.card?.el) {
  const { card } = asking;
  if (!card || !part) return;
  conversation.find(card.id);
  scroll.bring(part);
  fill();
  showWays();
}

for (const face of document.fonts) face.load().then(() => conversation.fit());

function fill() {
  if (inStrip) return;
  if (conversation.fill(() => scroll.settle())) draw();
}

let seen = 0;

let drawnWay = "";

function showWays() {
  if (inStrip) return;
  const card = asking.card?.el;
  if (card) keepQuestion(card);
  const way = card ? scroll.wayTo(card) : null;
  asking.point(way);
  const height = way ? `${asking.line.offsetHeight + LINE_GAP_PX}px` : "0px";
  if (`${way} ${height}` !== drawnWay) {
    drawnWay = `${way} ${height}`;
    for (const node of [fade, latest]) node.style.setProperty("--asking", height);
    scroll.resize(() => column.style.setProperty("--asking", way === "up" ? height : "0px"));
  }
  if (scroll.following) seen = turns.news;
  const more = turns.news - seen;
  latest.hidden = scroll.following || scroll.fitsWhole || way === "down";
  latest.lastElementChild!.textContent = more > 0 ? `Latest, ${more} new` : "Latest";
  maybeNeedOlder();
}

let askedOlderKey: string | null = null;
let inOlder = false;

function maybeNeedOlder() {
  if (opening || inOlder || inStrip || log.first <= 1) return;
  const needForScroll = box.clientHeight > 0 && box.scrollTop < Math.max(box.clientHeight * 2, OLDER_MARGIN_PX);
  const needForPlace = returning !== null && scroll.following;
  const needForFind = wanted !== null && wanted.seq < log.first;
  if (!needForScroll && !needForPlace && !needForFind) return;
  const until = needForFind ? wanted!.seq : undefined;
  const key = `${log.first}:${until ?? ""}`;
  if (askedOlderKey === key) return;
  askedOlderKey = key;
  send({ call: "needOlder", before: log.first, ...(until !== undefined && { until }) });
}

let drawing = 0;
let drawingHidden: ReturnType<typeof setTimeout> | undefined;
let opening = false;
function draw() {
  if (inStrip && document.hidden) {
    drawingHidden ??= setTimeout(() => {
      drawingHidden = undefined;
      drawNow();
    }, 0);
    return;
  }
  drawing ||= requestAnimationFrame(drawNow);
}

function drawNow() {
  cancelAnimationFrame(drawing);
  drawing = 0;
  if (drawingHidden !== undefined) {
    clearTimeout(drawingHidden);
    drawingHidden = undefined;
  }
  if (!summary) return;
  if (mood.trouble || mood.isAway) turns.begin();
  const before = asking.card?.id;
  if (log.missingAfter === null) turns.showDismissed(summary.asks_nothing);
  scroll.resize(() => {
    asking.update((turns.question ?? turns.secret)?.item ?? null, agentName(names, summary!.profile));
    conversation.update(hasLanded);
    permissionsWithoutNote.update(turns.permissionsWithoutNote, !opening);
    awaitedWithoutNote.update(awaitedSignInRows(), !opening);
    findingsShelf.update(automationFindingRows(), !opening);
    drawOutOfReach();
    drawSending();
    drawHeld();
  });
  const now = asking.card?.id;
  if (!inStrip && before && before !== now && before === answered) scroll.toBottom();
  hasLanded = false;
  drawAside();
  going.showSteps((helper) => turns.latestOf(helper));
  if (document.title !== summary.title) document.title = summary.title;
  askForMissing();
  spaceAfterLog();
  if (inStrip) {
    syncStrip();
    keepTime();
    return;
  }
  scroll.settle();
  if (now && before !== now) startAtQuestion();
  fill();
  showWays();
  keepTime();
  goToWanted();
}

let sentNow = new Map<Id, number>();
function sendNow(messages: Id[], shown: Id[], keepsWhatRuns: boolean) {
  for (const id of shown) sentNow.set(id, Date.now());
  send({ call: "interrupt", messages, keepsWhatRuns });
  draw();
}

const isSentNow = ({ id, held }: Queued) => sentNow.has(id) && !held;

function keepWhatIsStillSentNow() {
  const does = itDoes();
  const isAtWork = does === "running" || does === "starting";
  const left = isAtWork ? turns.queue.filter(isSentNow) : [];
  if (left.length !== sentNow.size) sentNow = new Map(left.map(({ id }) => [id, sentNow.get(id)!]));
}

const waitsInTray = (message: Sending) => goesInTray(message) || silence.keepsBack(message) !== null;

let drawnSending: { sending: Sending[]; sentNow: string } | null = null;
function drawSending() {
  keepWhatIsStillSentNow();
  silence.hear(sending);
  const goes = sending.filter((message) => !waitsInTray(message));
  const now = `${[...sentNow.keys()]} ${goes.map(({ id }) => id)}`;
  if (sending === drawnSending?.sending && now === drawnSending.sentNow) return;
  drawnSending = { sending, sentNow: now };
  const goesNow = turns.queue.filter(isSentNow).map((message) => ({ ...message, at_ms: sentNow.get(message.id)! }));
  onItsWay.update(goes, goesNow, summary!.seq === 0);
}

function itDoes(): Does {
  const { last } = turns;
  if (turns.isReading) return "starting";
  if (last?.state === "running" || last?.state === "paused") return last.state;
  return summary!.is_about_to_start ? "starting" : "idle";
}

let saidHeld = "";
function drawHeld() {
  const hasBegun = turns.isReading || turns.last?.state === "running";
  saidHeld = heldLine.update(!hasBegun && held?.of === thread ? held.now : null, !opening, host.platform === "desktop");
  startingLine.hidden = !turns.isReading && (hasBegun || !!saidHeld || mood.isAway || !summary!.is_about_to_start);
}

function dropWhatLanded() {
  const left = sending.filter((message) => turns.isStillSending(message));
  if (left.length === sending.length) return;
  sending = left;
  hasLanded = true;
}

function spaceAfterLog() {
  const blocks = afterLog.filter(({ el }) => !el.hidden).flatMap(({ el, kind }) => {
    const entries = el.matches(".entry") ? [el] : [...el.querySelectorAll<HTMLElement>(":scope > .entry")];
    return entries.filter((entry) => !entry.hidden).map((entry): Block => ({ el: entry, kind: entry.matches(".line") ? "detail" : kind }));
  });
  spaceBlocks(blocks, conversation.lastKind);
}

let drawnAside = "";
function drawAside() {
  const { asideRev } = turns;
  const queue = turns.queue.filter((message) => message.from === "you" && !isSentNow(message));
  const { profile, background, waiting: waitingFor } = summary!;
  const agent = agentName(names, profile);
  const does = itDoes();
  const isInATurn = turns.isReading || does === "running";
  const late = sending.filter((message) => waitsInTray(message) && !message.from).map(inTray);
  drawReason();
  tray.aims(summary!.goal);
  const now = `${asideRev} ${[...sentNow.keys()]} ${does} ${isInATurn} ${agent} ${late.map(({ id, unsent, held, content, replyTo }) => JSON.stringify([id, unsent, held, content, replyTo]))} ${JSON.stringify([background, waitingFor])}`;
  if (now === drawnAside) return;
  drawnAside = now;
  tray.update([...queue, ...late], agent, does);
  waits.update(isInATurn ? [] : waitingFor);
  going.update(turns.going, background);
}

function drawOutOfReach() {
  const its = absent?.of === thread ? absent.now : null;
  outOfReach.hidden = !its || log.events.length > 0 || summary!.is_about_to_start || (!permissionRows().length && !awaitedSignInRows().length);
  if (its) outOfReach.firstElementChild!.textContent = `${its.name} is offline. This conversation will be available when it reconnects.`;
}

let saidWhy = false;
function drawReason() {
  const yours = sending.filter((message) => waitsInTray(message) && !message.from && message.not_sent === null && !message.held);
  const silent = yours.map((message) => silence.keepsBack(message)).find((name) => name !== null) ?? null;
  const its = absent?.of === thread && !summary!.has_expired ? absent.now : null;
  const going = yours.filter(({ waits_for: who, is_only_here: isHere }) => isHere || (who !== null && who === its?.name));
  const reason = whyNotGoing(its, silent, going, Date.now());
  tray.explains(reason);
  if (saidWhy === (reason !== null)) return;
  saidWhy = !saidWhy;
  keepTime();
}

function dismiss(): boolean {
  if (menu.isOpen) menu.close();
  else if (viewer.open) {
    if (!viewer.cancelAnnotate()) viewer.close();
  } else if (cancelActiveImageAnnotator()) {
    return true;
  } else if (closePicker) closePicker();
  else if (asking.question?.isWarning) asking.question.dontSend();
  else if (tray.isBusy) tray.cancel();
  else if (!findBar.el.hidden) closeFind();
  else return false;
  return true;
}

function tellClosable() {
  const on = menu.isOpen || viewer.open || isImageAnnotating() || !!closePicker || !!asking.question?.isWarning || tray.isBusy || !findBar.el.hidden;
  if (on === toldClosable) return;
  toldClosable = on;
  send({ call: "closable", on });
}

function opensOrCloses() {
  box.inert = latest.inert = asking.line.inert = tray.hasSheetOpen;
  tellClosable();
  if (inStrip) syncStrip();
}

let ticking: ReturnType<typeof setTimeout> | undefined;
function keepTime() {
  clearTimeout(ticking);
  const { last } = turns;
  const since = mood.isAway ? null : ((last?.state === "running" ? last.workingSince : null) ?? summary?.background[0]?.since_ms ?? null);
  if (document.hidden || (since === null && !turns.going.length && !saidHeld && !saidWhy && !turns.keepsSecrets(Date.now()))) return;
  ticking = setTimeout(() => {
    tick();
    keepTime();
  }, since === null ? MINUTES_CHANGE_MS : 1000 - ((Date.now() - since) % 1000));
}
function tick() {
  if (!summary) return;
  drawHeld();
  if (sending.length) draw();
  else {
    drawReason();
    if (inStrip) syncStrip();
  }
  conversation.tick(clock());
  going.tick(clock());
  spaceAfterLog();
}
document.addEventListener("visibilitychange", () => {
  tick();
  keepTime();
});

let asked: { after: number; at: number } | null = null;
let askingAgain: ReturnType<typeof setTimeout> | undefined;
function askForMissing() {
  const after = log.missingAfter;
  catchingUp.hidden = after === null;
  clearTimeout(askingAgain);
  if (after === null) return void (asked = null);
  askingAgain = setTimeout(askForMissing, ASK_AGAIN_MS);
  if (asked?.after === after && Date.now() - asked.at < ASK_AGAIN_MS) return;
  asked = { after, at: Date.now() };
  send({ call: "needEvents", after });
}

function add(events: Event[], next: Summary, news: boolean) {
  if (!summary || next.seq >= summary.seq) summary = next;
  let clearsThought = false;
  let clearsTrouble = false;
  for (const event of log.add(events, next)) {
    turns.apply(event);
    if (CLEARS_THOUGHT.has(event.kind)) clearsThought = true;
    if (CLEARS_TROUBLE.has(event.kind)) clearsTrouble = true;
    if (news) aloud.hear(event, turns, agentName(names, summary.profile));
  }
  setAway();
  if (clearsTrouble) setTrouble();
  if (clearsThought) setThought();
}

function addWidgets(incoming: Record<string, Widget> | undefined): boolean {
  if (!incoming) return false;
  let changed = false;
  for (const [seq, widget] of Object.entries(incoming)) {
    const num = Number(seq);
    widgets.set(num, widget);
    if (turns.applyWidget(num, widget)) changed = true;
  }
  return changed;
}

function replay() {
  const before = turns;
  turns = new Turns(summary!.in_space);
  turns.showMade(made?.of === thread ? made.all : []);
  turns.showScreens(screens?.of === thread ? screens.open : null);
  turns.showSubthreads(subthreads?.of === thread ? subthreads.now : {});
  turns.showPermissions(permissionRows());
  turns.showBehind(summary!.background);
  turns.showWidgets(widgets);
  for (const event of log.events) turns.apply(event);
  turns.goOnFrom(before);
  pointedOut = null;
  seen += turns.news - before.news;
  earlier.hidden = log.first <= 1;
}

function put(events: Event[], fold: HTMLElement | null = null): boolean {
  if (!summary || !log.put(events)) return false;
  replay();
  const retake = () => conversation.retake(turns);
  if (fold && scroll.sees(fold)) scroll.keep(fold, retake);
  else scroll.resize(retake);
  drawNow();
  return true;
}

function setTrouble(trouble = "") {
  if (mood.trouble === trouble) return;
  mood.trouble = trouble;
  moodChanged();
}

function setThought(thought = "") {
  if ((mood.thought ?? "") === thought) return;
  mood.thought = thought;
  moodChanged();
}

function moodChanged() {
  scroll.resize(() => conversation.tick(clock()));
}

function setAway() {
  const { isAway, cutOff } = mood;
  const { away_since_ms: awaySince, cut_off: now } = summary!;
  mood.isAway = awaySince !== null || now !== null;
  mood.cutOff = now?.says ?? null;
  stopClock(awaySince, now?.since_ms ?? null);
  if (mood.isAway !== isAway || mood.cutOff !== cutOff) moodChanged();
  if (cutOff !== null && mood.cutOff === null) triesAgain();
  root.toggleAttribute("data-away", mood.isAway);
  root.toggleAttribute("data-cut-off", mood.cutOff !== null);
}

function setLook(next: Look) {
  look = next;
  wear(root, next);
}

let toldMotion = false;
function tellMotion() {
  if (toldMotion) return;
  toldMotion = true;
  onSystemMotion((lessMotion) => send({ call: "system", lessMotion }));
}

function whenStill(change: () => void) {
  if (host.platform === "mobile") scroll.whenStill(change);
  else change();
}

let returning: Place | null = null;

function showAll(place: Place | null | undefined, preservePlace = false) {
  conversation.show(turns);
  seen = turns.news;
  opening = true;
  drawNow();
  opening = false;
  openAt(place, preservePlace);
}

function drawNext() {
  if (!setExpired(summary!.has_expired)) return draw();
  menu.close();
  if (viewer.open) viewer.close();
  frames.clear();
  leaveAll();
  showAll(scroll.place, true);
}

function openAt(place: Place | null | undefined, preservePlace = false) {
  if (inStrip) {
    savedScroll ??= { following: !place, place: place ?? null, top: 0 };
    return;
  }
  scroll.toBottom();
  startAtQuestion();
  fill();
  const wantsPlace = place && (preservePlace || !asking.card) ? place : null;
  const node = wantsPlace && conversation.find(wantsPlace.key);
  if (node) scroll.goTo(node, wantsPlace.offset);
  returning = wantsPlace && !node && log.first > 1 ? wantsPlace : null;
  fill();
  showWays();
}

let wanted: { seq: number; words: string[]; isAway?: boolean; isReply?: boolean; land?: (landed: Landed | null) => void } | null = null;

let pointedOut: { spot: Spot; words: string[] } | null = null;

let landedNode: HTMLElement | null = null;

function pulseLanded(node: HTMLElement) {
  landedNode?.classList.remove("reply-landed");
  landedNode = node;
  void node.offsetWidth;
  node.classList.add("reply-landed");
  node.addEventListener("animationend", () => {
    node.classList.remove("reply-landed");
    if (landedNode === node) landedNode = null;
  }, { once: true });
}

function pointAgain(): HTMLElement | null {
  if (!pointedOut) return null;
  const { spot, words } = pointedOut;
  const revealed = conversation.reveal(spot);
  const line = words.length ? lineWith(revealed, words) : revealed;
  openAround(line);
  pointOut(line, words);
  return line;
}

function pointAtNothing() {
  pointedOut = null;
  pointOut(null);
}

function giveUp() {
  const land = wanted?.land;
  wanted = null;
  land?.(null);
}

let landing: object | null = null;

function landWith(land: (landed: Landed | null) => void, event: Event, isAway: boolean) {
  const landed = (away = isAway) => {
    const now = turns.spot(event);
    return now && landOn(now, away, event.kind === "asked");
  };
  const mine = (landing = {});
  const spot = turns.spot(event);
  const step = spot?.item?.is === "steps" ? withItsOwn(spot.item.steps).find(({ id }) => id === spot.step) : undefined;
  if (!step?.brief || wholeSteps.get(step.seq)) return land(landed());
  landed();
  wholeSteps.bring(step.seq, (came) => {
    if (landing === mine) land(landed(isAway || !came));
  });
}

function goToWanted() {
  if (inStrip) return;
  const event = wanted && log.at(wanted.seq);
  if (!wanted || !event) {
    if (wanted && wanted.seq <= 0) giveUp();
    else if (wanted && wanted.seq < log.first) maybeNeedOlder();
    else if (wanted && summary && wanted.seq <= summary.seq && log.missingAfter === null) giveUp();
    return;
  }
  const { words, isReply, land, isAway } = wanted;
  if (event.kind === "skipped" && !wanted.isAway) {
    const asked = wanted;
    return wholeTurns.bring(event.seq, (came) => {
      if (came || wanted !== asked) return;
      asked.isAway = true;
      goToWanted();
    });
  }
  wanted = null;
  const spot = turns.spot(event);
  if (land) return landWith(land, event, !!isAway);
  if (!spot || (isReply && !spot.item)) return;
  pointedOut = { spot, words };
  const target = pointAgain()!;
  scroll.goTo(target, box.clientHeight / 4);
  if (!words.length) pulseLanded(target);
  fill();
  showWays();
}

function tellDrawn(began: number) {
  const script = performance.now() - began;
  requestAnimationFrame(() => setTimeout(() => send({ call: "drawn", script })));
}

const hears: { [K in Tell["tell"]]: (told: Extract<Tell, { tell: K }>) => void } = {
  start(told) {
    ({ token, host, names } = told);
    setThreadTitles(names);
    setLook(told.look);
    root.style.setProperty("--pace", String(told.pace));
    root.dataset.platform = host.platform;
  },
  load({ thread: id, summary: next, events, widgets: initialWidgets, place, sending: unsent, picturesHere, view }) {
    const began = performance.now();
    viewMode = wantedView = view ?? "transcript";
    root.dataset.view = viewMode;
    for (const resolve of waiting.values()) resolve({ error: "The thread was closed." });
    waiting.clear();
    frames.clear();
    mermaidRenderer.clear();
    leaveAll();
    wholeStage = null;
    if (id !== thread) {
      closeFind();
      tray.clear();
      going.clear();
      askHost = null;
      savedScroll = null;
    }
    reportedStripHeight = 0;
    menu.close();
    closePicker?.();
    if (viewer.open) viewer.close();
    if (id !== thread) {
      opened.clear();
      pickedWidgets.clear();
      wholeSteps.clear();
      aloud.clear();
    }
    widgets.clear();
    addWidgets(initialWidgets);
    wholeTurns.clear();
    scroll.forgetWaiting();
    tellClosable();
    thread = id;
    setThread(id);
    areHere(picturesHere);
    for (const { content } of unsent) content.forEach(comesFromHere);
    log = new Log(events);
    turns = new Turns();
    drawnAside = "";
    pointAtNothing();
    sentNow.clear();
    summary = asked = wanted = returning = askedOlderKey = savedScroll = null;
    sending = unsent;
    summary = next;
    log.add([], next);
    replay();
    dropWhatLanded();
    hasLanded = false;
    setTrouble();
    setThought();
    setAway();
    setExpired(next.has_expired);
    showAll(place);
    find.again();
    tellMotion();
    tellDrawn(began);
  },
  viewMode({ view }) {
    wantedView = view;
    if (!thread || !summary) {
      viewMode = view;
      root.dataset.view = view;
      return;
    }
    if (viewMode === wantedView) return;
    whenStill(() => {
      if (!thread || !summary || viewMode === wantedView) return;
      viewMode = wantedView;
      root.dataset.view = viewMode;
      for (const key of [...opened]) {
        if (key.startsWith("work ")) opened.delete(key);
      }
      menu.close();
      closePicker?.();
      cancelActiveImageAnnotator();
      if (viewer.open) viewer.close();
      pointAtNothing();
      tellClosable();
      frames.clear();
      leaveAll();
      showAll(scroll.place, true);
    });
  },
  only({ thread: id, hasExpired, at, block, path, beside }) {
    const began = performance.now();
    thread = id;
    setThread(id);
    setExpired(hasExpired);
    areHere([]);
    frames.clear();
    mermaidRenderer.resetPending();
    leaveAll();
    cancelActiveImageAnnotator();
    menu.close();
    if (viewer.open) viewer.close();
    tellClosable();
    wholeStage = null;
    showAlone(drawWhole(block, at, { send, frames, mermaid: mermaidContext, path, beside }));
    tellDrawn(began);
  },
  gallery({ thread: id, hasExpired, pictures, at }) {
    const began = performance.now();
    thread = id;
    setThread(id);
    setExpired(hasExpired);
    areHere([]);
    frames.clear();
    mermaidRenderer.resetPending();
    leaveAll();
    cancelActiveImageAnnotator();
    menu.close();
    if (viewer.open) viewer.close();
    tellClosable();
    const items = pictures.map(asPicture);
    const { el: node, stage } = drawWholeGallery(items, at, send);
    wholeStage = stage;
    showAlone(node);
    tellDrawn(began);
  },
  viewPictures({ pictures, at }) {
    if (!pictures.length) return;
    const from = document.activeElement instanceof HTMLElement ? document.activeElement : document.body;
    viewer.look(pictures.map(asPicture), at, from);
  },
  showAt({ at }) {
    wholeStage?.go(at);
  },
  step({ seq, step, widget }) {
    wholeSteps.came(seq, step ? { step, ...(widget ? { widget } : {}) } : null);
    if (widget) {
      widgets.set(seq, widget);
      if (turns.applyWidget(seq, widget)) draw();
    }
    pointAgain();
  },
  widgets({ widgets: incoming, complete, range }) {
    if (!thread || !summary) return;
    let changed = false;
    if (complete && range) {
      const [first, last] = range;
      const keep = new Set(Object.keys(incoming ?? {}).map(Number));
      for (const seq of [...widgets.keys()]) {
        if (seq >= first && seq <= last && !keep.has(seq)) widgets.delete(seq);
      }
      if (turns.clearWidgetsInRange(first, last, keep)) changed = true;
    }
    if (addWidgets(incoming)) changed = true;
    if (changed) draw();
  },
  turn({ seq, events }) {
    whenStill(() => wholeTurns.came(seq, events && put(events, conversation.foldOver(seq)) ? true : null));
  },
  older({ events, widgets: olderWidgets, complete, range }) {
    if (complete && range) {
      const [first, last] = range;
      const keep = new Set(Object.keys(olderWidgets ?? {}).map(Number));
      for (const seq of [...widgets.keys()]) {
        if (seq >= first && seq <= last && !keep.has(seq)) widgets.delete(seq);
      }
      turns.clearWidgetsInRange(first, last, keep);
    }
    addWidgets(olderWidgets);
    const applyOlder = () => {
      inOlder = true;
      let added = false;
      try {
        added = put(events);
        if (added && returning && scroll.following) openAt(returning);
      } finally {
        inOlder = false;
      }
      if (added) maybeNeedOlder();
    };
    const isJumping = (returning !== null && scroll.following) || (wanted !== null && wanted.seq < log.first);
    if (isJumping) applyOlder();
    else whenStill(applyOlder);
  },
  append({ event, summary: next }) {
    if (!thread || !summary) return;
    add([event], next, true);
    dropWhatLanded();
    drawNext();
    find.news(event.seq, event.kind === "message_edited" || event.kind === "message_removed");
  },
  summary({ summary: next }) {
    if (!summary) return;
    const hasMoved = next.in_space !== summary.in_space;
    summary = next;
    if (hasMoved) {
      replay();
      scroll.resize(() => conversation.retake(turns));
    }
    setAway();
    tick();
    drawNext();
  },
  sending({ messages }) {
    if (!thread) return;
    for (const { content } of messages) content.forEach(comesFromHere);
    sending = messages.filter((message) => turns.isStillSending(message));
    draw();
  },
  live({ live: next }) {
    if (!thread) return;
    if (next.live === "trouble") {
      setThought();
      return setTrouble(next.text);
    }
    if (next.live === "thinking") {
      setTrouble();
      if (next.summary?.trim()) setThought(next.summary);
      return;
    }
    if (next.live !== "text") return;
    setTrouble();
    setThought();
    turns.hear(next, Date.now());
    draw();
  },
  printed({ task, printed }) {
    going.hear(task, printed);
  },
  workflow({ task, progress }) {
    going.setWorkflow(task, progress);
  },
  made({ thread: id, made: all }) {
    made = { of: id, all };
    if (id !== thread || !summary) return;
    turns.showMade(all);
    draw();
  },
  screens({ thread: id, open }) {
    screens = { of: id, open };
    if (id !== thread || !summary) return;
    turns.showScreens(open);
    draw();
  },
  subthreads({ thread: id, now }) {
    subthreads = { of: id, now };
    if (id !== thread || !summary) return;
    turns.showSubthreads(now);
    draw();
  },
  permissions({ thread: id, rows }) {
    const before = permissions?.of === id ? permissions.rows : null;
    permissions = { of: id, rows };
    if (id !== thread || !summary) return;
    if (before) aloud.hearPermissions(before, rows);
    turns.showPermissions(rows);
    draw();
  },
  awaitedSignIns({ thread: id, rows }) {
    awaitedSignIns = { of: id, rows };
    if (id !== thread || !summary) return;
    draw();
  },
  automationFindings({ thread: id, rows }) {
    automationFindings = { of: id, rows };
    if (id !== thread || !summary) return;
    draw();
  },
  absent({ thread: id, absent: now }) {
    absent = { of: id, now };
    draw();
  },
  held({ thread: id, held: now }) {
    held = { of: id, now };
    draw();
  },
  look({ look: next }) {
    setLook(next);
    frames.changed();
    mermaidRenderer.changed();
    const openDiagram = viewer.activeDiagram;
    if (openDiagram) {
      const { source, surface } = openDiagram;
      void mermaidRenderer.render(source, surface).then((result) => {
        if ("svg" in result && viewer.activeDiagram?.source === source) {
          viewer.updateDiagram(result.svg, result.width, result.height);
        }
      });
    }
  },
  names({ names: next }) {
    names = next;
    setThreadTitles(names);
    conversation.rename();
    draw();
  },
  inset({ bottom, joined }) {
    if (inStrip) {
      inset = Math.max(0, bottom);
      root.toggleAttribute("data-joined", joined);
      root.style.setProperty("--inset", `${inset}px`);
      return;
    }
    cover(() => {
      inset = Math.max(0, bottom);
      root.toggleAttribute("data-joined", joined);
      root.style.setProperty("--inset", `${inset}px`);
    });
  },
  strip({ on }) {
    setStrip(on);
  },
  refreshed() {
    pullToRefresh.finish();
  },
  computer(computer) {
    setComputer(computer);
    menu.close();
    if (!computer.isOffline) triesAgain();
    asking.secret?.draw();
    conversation.tick(clock());
  },
  answering({ answer }) {
    asking.sending(answer);
    if (inStrip) reportStripHeight();
  },
  reply({ text }) {
    if (!inStrip) scroll.toBottom();
    asking.answer(text);
    if (inStrip) syncStrip();
  },
  choose({ number }) {
    const option = asking.choose(number);
    if (!inStrip && option && scroll.wayTo(option)) bringQuestion(option);
  },
  settled(told) {
    if (told.about === "stop" && told.ended !== "done") {
      sentNow.clear();
      draw();
    }
    tray.settled(told);
  },
  media({ file, comes }) {
    mediaComes(file, comes);
  },
  latest() {
    scroll.toBottom();
  },
  copyMessage() {
    const said = messageNear(getSelection()?.anchorNode?.parentElement ?? document.activeElement)?.said;
    if (said) send({ call: "copy", text: said });
  },
  replyToMessage() {
    const selection = getSelection();
    const selectedHit = registeredSelectionTarget(selection);
    if (selectedHit) {
      selection?.removeAllRanges();
      send({ call: "replyTo", replyTo: selectedHit.replyTo });
      return;
    }
    const anchor =
      selection?.anchorNode instanceof Element
        ? selection.anchorNode
        : selection?.anchorNode?.parentElement ?? document.activeElement;
    const hit = registeredTargetAt(anchor instanceof Element ? anchor : null);
    if (hit) {
      selection?.removeAllRanges();
      send({ call: "replyTo", replyTo: hit.replyTo });
      return;
    }
    const message = messageNear(anchor);
    if (!message) return;
    let selected = "";
    if (selection && !selection.isCollapsed && selection.rangeCount > 0) {
      const range = selection.getRangeAt(0);
      if (!message.el.contains(range.commonAncestorContainer)) return;
      selected = selection.toString().trim();
    }
    const target = message.replyTarget(selected || undefined);
    if (!target) return;
    selection?.removeAllRanges();
    send({ call: "replyTo", replyTo: target });
  },
  find({ seq, words }) {
    find.yieldTo(seq);
    wanted = { seq, words };
    goToWanted();
  },
  openFind() {
    if (inStrip) return;
    pointAtNothing();
    find.open();
    scroll.resize(() => root.toggleAttribute("data-finding", true));
    findBar.open();
    tellClosable();
  },
  findWords({ words }) {
    if (words === null) return find.close();
    pointAtNothing();
    find.type(words);
  },
  findStep({ older }) {
    find.step(older);
  },
  matches(told) {
    find.take(told);
  },
  dismiss,
  secretTold({ request, error }) {
    asking.secretTold(request, error);
    if (inStrip) reportStripHeight();
  },
  frame({ id, address }) {
    addresses.get(id)?.(address);
    addresses.delete(id);
  },
  appReply({ id, reply }) {
    waiting.get(id)?.(reply);
    waiting.delete(id);
  },
};

const page: Page = {
  hear<K extends Tell["tell"]>(told: Extract<Tell, { tell: K }>) {
    hears[told.tell as K](told);
  },
};

Object.defineProperty(window, "meh", { value: Object.freeze(page) });

const OWN_KEYS = /^(?:Tab|Arrow.*|Page.*|Home|End)$/;
const HELD_KEYS = /^(?:Shift|Control|Alt|Meta|CapsLock)$/;
let typing = false;

document.addEventListener("keydown", ({ key }) => HELD_KEYS.test(key) || root.removeAttribute("data-pointing"), { capture: true });

document.addEventListener("keydown", (event) => {
  const { key, ctrlKey: ctrl, metaKey: meta, altKey: alt, shiftKey: shift } = event;
  const isDesktop = host.platform === "desktop";
  const isForWindow = isDesktop && !ctrl && !meta && !shift && (alt ? key === "F4" : key === "F11");
  if (isForWindow) {
    event.preventDefault();
    return send({ call: "key", key, ctrl, meta, alt, shift });
  }
  if (event.target instanceof HTMLInputElement || event.target instanceof HTMLTextAreaElement) return;
  if (HELD_KEYS.test(key) || event.isComposing) return;
  const plain = !ctrl && !meta && !alt;
  if (plain && (key === "ContextMenu" || (shift && key === "F10"))) return;
  if (alt && !ctrl && !meta && key === " ") return;
  if (key === "Escape" && plain && (event.repeat || dismiss())) return event.preventDefault();
  if (viewer.open) {
    if (plain && viewer.key(key)) event.preventDefault();
    return;
  }
  if (wholeStage && plain && wholeStage.key(key)) return event.preventDefault();
  if (!typing) {
    if (OWN_KEYS.test(key) && !(ctrl && key === "Tab")) return;
    if (plain && (key === " " || key === "Enter")) return;
    if ((ctrl || meta) && !shift && !alt && /^(?:[ac]|Insert)$/i.test(key)) return;
  }
  typing = true;
  event.preventDefault();
  send({ call: "key", key, ctrl, meta, alt, shift });
});

document.addEventListener("keyup", ({ key }) => {
  if (/^(?:Escape|i|Control|Meta)$/i.test(key)) send({ call: "released", key });
});

document.addEventListener(
  "pointerdown",
  () => {
    typing = false;
    root.setAttribute("data-pointing", "");
    pointAtNothing();
    send({ call: "pressed" });
  },
  { capture: true, passive: true },
);
document.documentElement.addEventListener("mouseenter", () => send({ call: "entered" }));

window.addEventListener("blur", () => {
  if (document.activeElement instanceof HTMLIFrameElement) send({ call: "pressed" });
});

let told: string | null = null;
let telling: ReturnType<typeof setTimeout> | undefined;
function tellPlace(place: Place | null) {
  const now = `${thread} ${JSON.stringify(place)}`;
  if (now === told) return;
  told = now;
  send({ call: "place", place });
}
box.addEventListener(
  "scroll",
  () => {
    if (inStrip) return;
    clearTimeout(telling);
    const from = thread;
    telling = setTimeout(() => {
      telling = undefined;
      if (inStrip || thread !== from) return;
      tellPlace(scroll.place);
    }, 250);
  },
  { passive: true },
);

post({ call: "ready", key: location.hash.slice(1) });
