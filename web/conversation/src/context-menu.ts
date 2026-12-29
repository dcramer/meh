import { placesFor } from "./remote-host.ts";
import { type IconName, el, icon } from "./dom.ts";
import { linkAt } from "./links.ts";
import type { Send } from "./markdown-view.ts";
import { type MessageView, messageAt } from "./message-view.ts";
import { open } from "./motion.ts";
import { registeredSelectionTarget, registeredTargetAt } from "./replies/targets.ts";

const HAS_ITS_OWN_MENU = "a, img, input, textarea";
const TEXT_CONTROL_OR_LINK = "a, input, textarea";
const COPIED_MS = 700;
const FROM_THE_EDGE = 8;

export class ContextMenu {
  readonly el = el("div", { class: "menu", hidden: true });
  #send: Send;
  #changed: () => void;
  #hasMouse: () => boolean;
  #hadSelection = false;
  #closing: ReturnType<typeof setTimeout> | undefined;

  constructor(send: Send, changed: () => void, hasMouse: () => boolean) {
    this.#send = send;
    this.#hasMouse = hasMouse;
    this.#changed = changed;
    this.el.setAttribute("role", "menu");
    document.addEventListener("pointerdown", ({ target }) => {
      this.#noteSelection();
      if (!this.el.contains(target as Node)) this.close();
    }, { capture: true, passive: true });
    document.addEventListener("keydown", () => this.#noteSelection(), { capture: true, passive: true });
    this.el.addEventListener("keydown", (event) => this.#pressed(event));
    document.addEventListener("contextmenu", (event) => this.#asked(event));
    document.addEventListener("scroll", () => this.close(), { capture: true, passive: true });
    window.addEventListener("resize", () => this.close());
    window.addEventListener("blur", () => this.close());
  }

  get isOpen(): boolean {
    return !this.el.hidden;
  }

  close() {
    clearTimeout(this.#closing);
    if (!this.isOpen) return;
    this.el.hidden = true;
    this.#changed();
  }

  #noteSelection() {
    this.#hadSelection = !getSelection()?.isCollapsed;
  }

  #asked(event: MouseEvent) {
    const at = event.target as Element;
    if (this.el.contains(at)) return event.preventDefault();
    const message = messageAt(at);
    if (!at.closest(TEXT_CONTROL_OR_LINK)) {
      const selectedTarget = registeredSelectionTarget(getSelection());
      if (selectedTarget) {
        event.preventDefault();
        const copyText = selectedTarget.copyText ?? selectedTarget.replyTo.excerpt;
        return this.#show(
          [
            line("reply", "Reply", () => {
              this.#send({ call: "replyTo", replyTo: selectedTarget.replyTo });
              this.close();
            }),
            ...(copyText ? [this.#copyLine(selectedTarget.copyLabel ?? "Copy", () => copyText)] : []),
          ],
          event,
          at,
        );
      }
    }
    const selected = message && !at.closest(HAS_ITS_OWN_MENU) ? selectionIn(message) : "";
    if (selected && message) {
      const target = message.replyTarget(selected);
      if (!target) return;
      event.preventDefault();
      return this.#show(
        [
          line("reply", "Reply", () => {
            this.#send({ call: "replyTo", replyTo: target });
            this.close();
          }),
          this.#copyLine("Copy", () => selected),
          this.#copyLine("Copy message", () => message.said),
        ],
        event,
        at,
      );
    }
    if (this.#hadSelection) return;
    const url = this.#hasMouse() ? linkAt(at) : null;
    if (url) {
      event.preventDefault();
      return this.#show(this.#linkLines(url), event, at);
    }
    if (!at.closest(TEXT_CONTROL_OR_LINK)) {
      const hit = registeredTargetAt(at, event);
      if (hit) {
        event.preventDefault();
        return this.#show(
          [
            line("reply", "Reply", () => {
              this.#send({
                call: "replyTo",
                replyTo: hit.replyTo,
                ...(hit.snapshot && { snapshot: hit.snapshot }),
              });
              this.close();
            }),
            ...(hit.copyText ? [this.#copyLine(hit.copyLabel ?? "Copy", () => hit.copyText!)] : []),
            ...(hit.extraLines ?? []).map((extra) =>
              line(extra.icon, extra.label, () => {
                extra.run();
                this.close();
              }),
            ),
          ],
          event,
          at,
        );
      }
    }
    if (at.closest(HAS_ITS_OWN_MENU)) return;
    if (message?.said || this.#hasMouse()) event.preventDefault();
    if (!message?.said) return this.close();
    const target = message.replyTarget();
    this.#show(
      [
        ...(target
          ? [
              line("reply", "Reply", () => {
                this.#send({ call: "replyTo", replyTo: target });
                this.close();
              }),
            ]
          : []),
        this.#copyLine("Copy message", () => message.said),
        el("div", { class: "when" }, message.when),
      ],
      event,
      at,
    );
  }

  #pressed(event: KeyboardEvent) {
    const { key } = event;
    if (key === "Enter" || key === " ") return event.stopPropagation();
    if (key !== "ArrowDown" && key !== "ArrowUp") return;
    event.preventDefault();
    event.stopPropagation();
    const lines = [...this.el.querySelectorAll("button")];
    const at = lines.indexOf(document.activeElement as HTMLButtonElement) + (key === "ArrowDown" ? 1 : -1);
    lines.at(at % lines.length)!.focus({ preventScroll: true });
  }

  #linkLines(url: string): HTMLElement[] {
    const { browser, panel } = placesFor(url);
    const opens = (name: IconName, says: string, outside: boolean) =>
      line(name, says, () => {
        this.#send({ call: "openLink", url, ...(outside && { outside }) });
        this.close();
      });
    return [
      ...(browser ? [opens("outside", "Open in your browser", true)] : []),
      ...(panel ? [opens("panel", "Open in the panel", false)] : []),
      this.#copyLine("Copy link", () => url),
    ];
  }

  #mount(at: Element | null) {
    const host = at?.closest("dialog[open]") ?? document.body;
    if (this.el.parentElement !== host) host.append(this.el);
  }

  #show(lines: HTMLElement[], { clientX: x, clientY: y }: MouseEvent, at: Element | null) {
    getSelection()?.removeAllRanges();
    this.#hadSelection = false;
    clearTimeout(this.#closing);
    this.#mount(at);
    this.el.replaceChildren(...lines);
    this.el.hidden = false;
    const { offsetWidth, offsetHeight } = this.el;
    this.el.style.left = `${Math.max(FROM_THE_EDGE, Math.min(x, innerWidth - offsetWidth - FROM_THE_EDGE))}px`;
    this.el.style.top = `${Math.max(FROM_THE_EDGE, Math.min(y, innerHeight - offsetHeight - FROM_THE_EDGE))}px`;
    open(this.el);
    lines[0]!.focus({ preventScroll: true });
    this.#changed();
  }

  #copyLine(says: string, text: () => string): HTMLButtonElement {
    const button = line("copy", says, () => this.#copy(text(), button));
    return button;
  }

  #copy(text: string, button: HTMLButtonElement) {
    this.#send({ call: "copy", text });
    button.replaceChildren(icon("done"), "Copied");
    clearTimeout(this.#closing);
    this.#closing = setTimeout(() => this.close(), COPIED_MS);
  }
}

function line(name: IconName, says: string, act: () => void): HTMLButtonElement {
  const button = el("button", { onclick: act }, icon(name), says);
  button.setAttribute("role", "menuitem");
  return button;
}

function selectionIn(message: MessageView): string {
  const selection = getSelection();
  if (!selection || selection.isCollapsed || selection.rangeCount === 0) return "";
  const range = selection.getRangeAt(0);
  if (!message.el.contains(range.commonAncestorContainer)) return "";
  return selection.toString().trim();
}
