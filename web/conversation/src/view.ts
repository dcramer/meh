import type { AppFrames } from "./app-frame.ts";
import type { Names } from "./bridge.ts";
import { drawCard, drawValue } from "./cards.ts";
import { el, icon } from "./dom.ts";
import { type Entry, type Placed, type PlacedStep, standsAlone } from "./entries.ts";
import { MarkdownView, type Send, codeBlock, diff, drawSaid } from "./markdown-view.ts";
import { arrive, arriving, carryOn, open as opened } from "./motion.ts";
import type { Id, Live, Summary } from "./proto.ts";
import { looksSecret } from "./secret.ts";
import { clock, clockOn } from "./time.ts";
import * as words from "./words.ts";

export interface ViewContext {
  send: Send;
  frames: AppFrames;
  names: Names;
  summary: Summary;
  now: number;
}

type Of<K extends Entry["is"]> = Extract<Entry, { is: K }>;
type Drawn = { rev: string; el: HTMLElement; is: Entry["is"]; update?: (entry: Of<"message">) => void };

/** Draws entries by key, and touches only the ones that changed. */
export class Conversation {
  readonly el = el("div", { class: "log" });
  #drawn = new Map<string, Drawn>();
  /** What you opened stays open when its entry is drawn again. */
  #opened = new Set<string>();
  #question: QuestionCard | null = null;
  /** What's there when a thread opens isn't news. */
  #opening = true;

  update(entries: Entry[], context: ViewContext) {
    const keep = new Set(entries.map((entry) => entry.key));
    for (const [key, drawn] of this.#drawn) {
      if (keep.has(key)) continue;
      drawn.el.remove();
      this.#drawn.delete(key);
    }
    let turn = 0;
    for (const entry of entries) {
      const drawn = this.#drawn.get(entry.key);
      if (drawn?.rev === entry.rev) continue;
      // Updated in place, so live text becomes the final message without a flicker.
      if (drawn?.update && entry.is === "message") {
        drawn.update(entry);
        drawn.rev = entry.rev;
        continue;
      }
      const next = this.#draw(entry, context);
      next.el.dataset.key = entry.key;
      const at = drawn ? arriving(drawn.el) : null;
      drawn?.el.replaceWith(next.el);
      // A question that was answered is another thing in the same place.
      if (!this.#opening && drawn?.is !== next.is) arrive(next.el, turn++);
      else carryOn(at, next.el);
      this.#drawn.set(entry.key, next);
    }
    // Moving a frame restarts it, so an element already in place is never touched.
    let at = this.el.firstElementChild;
    for (const entry of entries) {
      const node = this.#drawn.get(entry.key)!.el;
      if (node === at) at = at.nextElementSibling;
      else this.el.insertBefore(node, at);
    }
    if (!entries.some((entry) => entry.is === "question")) this.#question = null;
    this.#opening = false;
  }

  clear() {
    this.#drawn.clear();
    this.#opened.clear();
    this.#question = null;
    this.#opening = true;
    this.el.replaceChildren();
  }

  /** Names changed, so anything drawn with one is drawn again. Messages have none, and may hold a running app. */
  redraw() {
    for (const drawn of this.#drawn.values()) if (drawn.is !== "message" && drawn.is !== "card") drawn.rev = "";
  }

  get question(): QuestionCard | null {
    return this.#question;
  }

  #draw(entry: Entry, context: ViewContext): Drawn {
    const { names, summary, now, send } = context;
    const made = (node: HTMLElement): Drawn => ({ rev: entry.rev, el: node, is: entry.is });
    const agent = words.agentName(names, summary.profile);

    switch (entry.is) {
      case "message":
        return drawMessage(entry, context);
      case "card":
        return made(row(entry, false, drawCard(entry.placed.block, entry.placed.ref, this.#parts(words.madeBy(entry.by), send), context)));
      case "steps":
        return made(this.#steps(entry, context));
      case "question":
        this.#question = new QuestionCard(entry, agent, send);
        return made(row(entry, true, this.#question.el));
      case "answered":
        return made(line(entry.answer ? "done" : "note", ...this.#parts(words.answered(entry, agent, names, now), send)));
      case "subthread": {
        const open = el("button", { class: "link", onclick: () => send({ call: "openPanel", name: "thread", detail: entry.thread }) }, entry.title);
        const finished = entry.summary === null ? [] : [" It finished. ", ...drawSaid(entry.summary, send)];
        return made(line("subthread", "Started a subthread, ", open, ".", ...finished));
      }
      case "pause": {
        const said = words.paused(entry, words.profileName(names, summary.profile), now);
        const stop = el("button", { class: "link", onclick: () => send({ call: "dontResume" }) }, "Don't resume");
        return made(line("paused", said, ...(entry.auto && !entry.over ? [" ", stop] : [])));
      }
      case "pr": {
        const said = drawPrNote(entry, send);
        const fix = el("button", { class: "button", onclick: () => {
          fix.disabled = true;
          send({ call: "askToFix", seq: entry.seq });
        } }, `Ask ${agent === "The agent" ? "the agent" : agent} to fix`);
        // The news is what the mark is about, not how the pull request is doing overall.
        const mark = /^Checks failed/.test(entry.note) ? "failed" : entry.pr.state === "merged" ? "done" : "pull";
        return made(line(mark, ...said, ...(entry.open && words.needsFix(entry.pr) ? [" ", fix] : [])));
      }
      case "model":
        return made(line("model", words.modelChanged(entry.choice, names)));
      case "note":
        return made(line("note", ...drawSaid(entry.text, send)));
      case "stopped":
        return made(line("note", `Stopped at ${clockOn(entry.at, now)}.`));
      case "failed": {
        const said = entry.error.trim();
        const long = said.includes("\n") || said.length > 200;
        const node = line("failed", "The turn failed. ", ...(long ? [] : drawSaid(said, send)));
        if (long) node.lastElementChild!.append(el("pre", { class: "code" }, said));
        return made(node);
      }
    }
  }

  #steps(entry: Of<"steps">, context: ViewContext): HTMLElement {
    const { send } = context;
    const running = entry.active && entry.steps.some((step) => step.status === "running");
    const only = entry.steps.length === 1 ? entry.steps[0]! : null;
    const mark = running ? "running" : only && isTrouble(only) ? "failed" : entry.steps.every((step) => step.action === "run") ? "run" : "steps";
    const said = el("span", {}, ...this.#parts(words.stepsSentence(entry), send));
    const node = line(mark, said);

    const details = only ? this.#output(only, send) : el("ol", { class: "steps" }, ...entry.steps.map((step) => this.#step(step, entry.active, send)));
    if (details) {
      details.hidden = !this.#opened.has(entry.key);
      const what = only ? "output" : "steps";
      said.append(" ", this.#toggle(entry.key, details, `Show ${what}`, `Hide ${what}`));
      node.lastElementChild!.append(details);
    }
    return node;
  }

  #step(step: PlacedStep, active: boolean, send: Send): HTMLElement {
    const running = active && step.status === "running";
    const mark = el("span", { class: "mark" }, running ? icon("running") : isTrouble(step) ? icon("failed") : null);
    const said = el("div", {}, ...this.#parts(words.stepLine(step, active), send));
    for (const file of step.files ?? []) {
      const open = el("button", { class: "link", onclick: () => send({ call: "openPanel", name: "changes", detail: file.path }) }, "Open changes");
      if (step.files!.length > 1) open.textContent = `Open ${file.path}`;
      said.append(" ", open);
    }
    const output = this.#output(step, send);
    if (output) {
      const key = `step ${step.id}`;
      output.hidden = !this.#opened.has(key);
      said.append(" ", this.#toggle(key, output, "Show output", "Hide output"), output);
    }
    return el("li", {}, mark, said);
  }

  #output(step: PlacedStep, send: Send): HTMLElement | null {
    const blocks = (step.result ?? []).filter((block) => !standsAlone(block));
    const text = words.output(step).replace(/\x1b\[[0-9;?]*[A-Za-z]/g, "").trimEnd();
    const values = blocks.flatMap((block) => (block.type === "structured" ? [drawValue(block.value)] : []));
    if (!text && !values.length) return null;
    const isDiff = step.action === "edit" && /^@@ /m.test(text);
    return el("div", { class: "output" }, text ? (isDiff ? diff(text) : codeBlock(text, "", send)) : null, ...values);
  }

  #toggle(key: string, details: HTMLElement, show: string, hide: string): HTMLElement {
    const button = el("button", { class: "link", onclick: () => {
      details.hidden = !details.hidden;
      if (details.hidden) this.#opened.delete(key);
      else {
        this.#opened.add(key);
        opened(details);
      }
      draw();
    } });
    const draw = () => {
      button.textContent = details.hidden ? show : hide;
      button.setAttribute("aria-expanded", String(!details.hidden));
    };
    draw();
    return button;
  }

  #parts(parts: words.Part[], send: Send): Node[] {
    return parts.flatMap((part): Node[] => {
      if (typeof part === "string") return part ? [document.createTextNode(part)] : [];
      if ("code" in part) return [el("code", {}, part.code)];
      if ("strong" in part) return [el("strong", {}, ...drawSaid(part.strong, send))];
      if ("added" in part) return [el("span", { class: "added" }, `+${part.added}`)];
      if ("removed" in part) return [el("span", { class: "removed" }, `−${part.removed}`)];
      return drawSaid(part.said, send);
    });
  }
}

/** Text that is still arriving, shown at the end until its message is logged. */
export class LiveText {
  #texts = new Map<Id, { text: string; at: number }>();

  add(live: Extract<Live, { live: "text" }>, at: number) {
    const known = this.#texts.get(live.message);
    if (known) known.text += live.append;
    else this.#texts.set(live.message, { text: live.append, at });
  }

  /** The log has the final words for these. */
  settle(ids: Iterable<Id>) {
    for (const id of ids) this.#texts.delete(id);
  }

  clear() {
    this.#texts.clear();
  }

  get arriving(): boolean {
    return this.#texts.size > 0;
  }

  entries(): Entry[] {
    return [...this.#texts].map(([id, { text, at }]): Entry => {
      const content: Placed[] = [{ block: { type: "text", text }, ref: { seq: 0, index: 0 } }];
      return { key: id, rev: `live ${text.length}`, at, is: "message", from: "agent", content, timed: false };
    });
  }
}

function drawMessage(entry: Of<"message">, context: ViewContext): Drawn {
  const what = el("div", { class: "what" });
  const node = row(entry, entry.timed, what);
  node.classList.add(entry.from === "agent" ? "agent" : "you");
  // Another agent's message is markdown. Yours is exactly what you typed.
  const options = { plain: entry.from === "you" };
  const texts: (MarkdownView | null)[] = [];
  if (entry.from === "thread") what.append(el("p", { class: "from" }, "From another thread"));
  const first = what.childElementCount;

  const update = ({ content, timed, at }: Of<"message">) => {
    content.forEach(({ block, ref }, i) => {
      if (block.type === "text") {
        let view = texts[i];
        if (!view) {
          view = texts[i] = new MarkdownView(context.send, options);
          what.insertBefore(view.el, what.children[first + i] ?? null);
        }
        view.update(block.text);
      } else if (!what.children[first + i]) {
        texts[i] = null;
        what.append(drawCard(block, ref, [], context));
      }
    });
    if (timed) node.querySelector(".when")!.textContent = clock(at);
  };
  update(entry);
  return { rev: entry.rev, el: node, is: "message", update };
}

/** The number in the sentence opens the pull request. */
function drawPrNote(entry: Of<"pr">, send: Send): Node[] {
  const { note, pr } = entry;
  const number = `#${pr.number}`;
  const said = note || words.pullRequest(pr);
  const at = said.indexOf(number);
  const open = (label: string) => el("button", { class: "link", title: pr.url, onclick: () => send({ call: "openLink", url: pr.url }) }, label);
  if (at < 0) return [...drawSaid(said, send), document.createTextNode(" "), open(number)];
  return [...drawSaid(said.slice(0, at), send), open(number), ...drawSaid(said.slice(at + number.length), send)];
}

function row(entry: Entry, timed: boolean, what: HTMLElement): HTMLElement {
  const when = el("time", { class: "when", title: new Date(entry.at).toLocaleString() }, timed && clock(entry.at));
  return el("div", { class: "entry" }, when, what);
}

function line(mark: Parameters<typeof icon>[0], ...said: (Node | string)[]): HTMLElement {
  return el("div", { class: "entry line" }, el("span", { class: "mark" }, icon(mark)), el("div", {}, ...said));
}

/** How long to wait for the answer to come back in the log before letting you try again. */
const ANSWER_MS = 10_000;

export class QuestionCard {
  readonly el: HTMLElement;
  readonly choices: string[];
  #id: Id;
  #send: Send;
  #options: HTMLElement;
  #hint = el("p", { class: "small" });
  #warning = el("div", { class: "warning", hidden: true });
  #usual: string;

  constructor(entry: Of<"question">, agent: string, send: Send) {
    this.#id = entry.id;
    this.#send = send;
    this.choices = entry.choices;
    this.#usual = hint(entry.choices.length);
    this.#hint.textContent = this.#usual;

    const question = new MarkdownView(send);
    question.update(entry.question);
    this.#options = el("div", { class: "options" }, ...entry.choices.map((choice, i) =>
      el(
        "button",
        { class: "option", onclick: () => this.answer(choice) },
        i < 9 ? el("kbd", {}, String(i + 1)) : el("span"),
        el("span", {}, ...drawSaid(choice, () => {})),
        i === entry.pick && el("span", { class: "pick" }, agent === "The agent" ? "The agent's pick" : `${agent}'s pick`),
      ),
    ));
    this.el = el(
      "div",
      { class: "question", label: `${agent} needs you` },
      el("p", { class: "small" }, icon("note"), `${agent} needs you`),
      question.el,
      entry.choices.length > 0 && this.#options,
      this.#hint,
      this.#warning,
    );
    this.el.setAttribute("role", "group");
    // The one amber thing on the page (NY1).
    this.el.querySelector(".icon")!.replaceWith(el("span", { class: "needs-you" }));
  }

  /** Warns first if it looks like something you wouldn't want kept in a thread (NY2). */
  answer(text: string) {
    if (!text.trim() || this.#sending) return;
    if (!looksSecret(text)) return this.#go(text);
    this.#warning.replaceChildren(
      el("p", {}, "That looks like a password or a key. The agent would see it, and it would stay in this thread."),
      el("button", { class: "button", onclick: () => this.#go(text) }, "Send it anyway"),
      el("button", { class: "button main", onclick: () => this.#warned(false) }, "Don't send it"),
    );
    this.#warned(true);
    this.#warning.querySelector<HTMLButtonElement>(".main")!.focus();
  }

  get #sending() {
    return this.el.classList.contains("sending");
  }

  #warned(on: boolean) {
    this.#warning.hidden = !on;
    this.#hint.hidden = on;
  }

  #go(text: string) {
    this.#warned(false);
    this.#busy(true);
    this.#send({ call: "answer", question: this.#id, text });
    setTimeout(() => {
      if (this.el.isConnected) this.#busy(false);
    }, ANSWER_MS);
  }

  #busy(on: boolean) {
    this.el.classList.toggle("sending", on);
    for (const option of this.#options.querySelectorAll("button")) option.disabled = on;
    this.#hint.textContent = on ? "Sending your answer." : this.#usual;
  }
}

function hint(choices: number): string {
  if (choices === 0) return "Reply in your own words below.";
  const keys = Math.min(choices, 9);
  const which = keys === 1 ? "1" : `1 ${keys === 2 ? "or" : "to"} ${keys}`;
  return `Press ${which}, or reply in your own words below.`;
}

/** Agents run things to see what happens, so an exit code is no cause for a red mark. */
function isTrouble(step: PlacedStep): boolean {
  return step.status === "failed" && words.exitCode(step) === null;
}
