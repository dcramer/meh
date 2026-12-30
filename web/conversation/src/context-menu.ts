import { placesFor } from "./remote-host.ts";
import { type IconName, el, icon } from "./dom.ts";
import { linkAt } from "./links.ts";
import type { Send } from "./markdown-view.ts";
import { type MessageView, messageAt } from "./message-view.ts";
import { open } from "./motion.ts";
import { type ReplyHit, registeredSelectionMatch, registeredTargetAt } from "./replies/targets.ts";

const HAS_ITS_OWN_MENU = "a, img, input, textarea";
const TEXT_CONTROL_OR_LINK = "a, input, textarea";
const EDITABLE = "input, textarea, [contenteditable=''], [contenteditable='true']";
const COPIED_MS = 700;
const FROM_THE_EDGE = 8;
const IS_MAC = /Mac|iPhone|iPad/i.test(navigator.platform || navigator.userAgent);

interface CapturedSelection {
  range: Range;
  text: string;
}

type SelectionTarget =
  | { is: "registered"; hit: ReplyHit }
  | { is: "message"; message: MessageView; selected: string };

export class ContextMenu {
  readonly el = el("div", { class: "menu", hidden: true });
  #send: Send;
  #changed: () => void;
  #hasMouse: () => boolean;
  #hadSelection = false;
  #rightClickSelection: CapturedSelection | null = null;
  #preservedRange: Range | null = null;
  #closing: ReturnType<typeof setTimeout> | undefined;

  constructor(send: Send, changed: () => void, hasMouse: () => boolean) {
    this.#send = send;
    this.#hasMouse = hasMouse;
    this.#changed = changed;
    this.el.setAttribute("role", "menu");
    document.addEventListener("pointerdown", (event) => {
      const target = event.target as Node | null;
      if (!this.el.contains(target)) this.close();
      if (isContextClick(event)) {
        this.#captureSelection();
      } else if (!this.el.contains(target)) {
        this.#rightClickSelection = null;
        this.#noteSelection();
      }
    }, { capture: true, passive: true });
    document.addEventListener("mousedown", (event) => {
      if (this.el.contains(event.target as Node)) {
        event.preventDefault();
        return;
      }
      if (!isContextClick(event)) return;
      const at = event.target instanceof Element ? event.target : null;
      if (at?.closest(EDITABLE)) return;
      const active = this.#activeSelection()?.captured ?? this.#captureSelection();
      if (!active) return;
      if (resolveSelectionTarget(at, active.range, active.text)) {
        event.preventDefault();
      }
    }, { capture: true });
    document.addEventListener("keydown", () => {
      this.#rightClickSelection = null;
      this.#noteSelection();
    }, { capture: true, passive: true });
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
    this.#preservedRange = null;
    if (!this.isOpen) return;
    this.el.hidden = true;
    this.#changed();
  }

  #noteSelection() {
    this.#hadSelection = !getSelection()?.isCollapsed;
  }

  #clearSelection() {
    getSelection()?.removeAllRanges();
    this.#hadSelection = false;
    this.#rightClickSelection = null;
    this.#preservedRange = null;
  }

  #captureSelection(): CapturedSelection | null {
    const selection = getSelection();
    if (!selection || selection.isCollapsed || selection.rangeCount === 0) {
      this.#hadSelection = false;
      this.#rightClickSelection = null;
      return null;
    }
    const text = selection.toString();
    if (!text.trim()) {
      this.#hadSelection = false;
      this.#rightClickSelection = null;
      return null;
    }
    const captured = { range: selection.getRangeAt(0).cloneRange(), text };
    this.#hadSelection = true;
    this.#rightClickSelection = captured;
    return captured;
  }

  #activeSelection(): { captured: CapturedSelection; restored: boolean } | null {
    const selection = getSelection();
    if (selection && !selection.isCollapsed && selection.rangeCount > 0) {
      const text = selection.toString();
      if (text.trim()) {
        return { captured: { range: selection.getRangeAt(0), text }, restored: false };
      }
    }
    const saved = this.#rightClickSelection;
    if (
      saved &&
      !saved.range.collapsed &&
      saved.range.startContainer.isConnected &&
      saved.range.endContainer.isConnected &&
      saved.text.trim()
    ) {
      return { captured: saved, restored: true };
    }
    return null;
  }

  #asked(event: MouseEvent) {
    const at = event.target as Element;
    if (this.el.contains(at)) return event.preventDefault();
    const active = this.#activeSelection();
    this.#rightClickSelection = null;
    if (active && !at.closest(EDITABLE)) {
      const resolved = resolveSelectionTarget(at, active.captured.range, active.captured.text);
      if (resolved) {
        if (active.restored) restoreSelection(active.captured.range);
        if (resolved.is === "registered") {
          event.preventDefault();
          const copyText = resolved.hit.copyText ?? resolved.hit.replyTo.excerpt;
          return this.#show(
            [
              line("reply", "Reply", () => {
                this.#clearSelection();
                this.#send({ call: "replyTo", replyTo: resolved.hit.replyTo });
                this.close();
              }),
              ...(copyText ? [this.#copyLine(resolved.hit.copyLabel ?? "Copy", () => copyText)] : []),
            ],
            event,
            at,
            active.captured.range,
          );
        }
        const target = resolved.message.replyTarget(resolved.selected);
        if (!target) return;
        event.preventDefault();
        return this.#show(
          [
            line("reply", "Reply", () => {
              this.#clearSelection();
              this.#send({ call: "replyTo", replyTo: target });
              this.close();
            }),
            this.#copyLine("Copy", () => resolved.selected),
            this.#copyLine("Copy message", () => resolved.message.said),
          ],
          event,
          at,
          active.captured.range,
        );
      }
    }
    if (this.#hadSelection) return;
    const message = messageAt(at);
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
    if (this.#preservedRange) restoreSelection(this.#preservedRange);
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

  #show(
    lines: HTMLElement[],
    { clientX: x, clientY: y }: MouseEvent,
    at: Element | null,
    preserveRange: Range | null = null,
  ) {
    const savedRange = preserveRange ? preserveRange.cloneRange() : null;
    if (!savedRange) {
      this.#clearSelection();
    } else {
      this.#preservedRange = savedRange;
    }
    clearTimeout(this.#closing);
    this.#mount(at);
    this.el.replaceChildren(...lines);
    this.el.hidden = false;
    const { offsetWidth, offsetHeight } = this.el;
    this.el.style.left = `${Math.max(FROM_THE_EDGE, Math.min(x, innerWidth - offsetWidth - FROM_THE_EDGE))}px`;
    this.el.style.top = `${Math.max(FROM_THE_EDGE, Math.min(y, innerHeight - offsetHeight - FROM_THE_EDGE))}px`;
    open(this.el);
    lines[0]!.focus({ preventScroll: true });
    if (savedRange) {
      restoreSelection(savedRange);
    }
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

function isContextClick(event: MouseEvent): boolean {
  return event.button === 2 || (IS_MAC && event.button === 0 && event.ctrlKey);
}

function shouldDeferLinkToDefaultMenu(at: Element | null, range: Range): boolean {
  const link = at?.closest("a");
  if (!link) return false;
  return link.contains(range.commonAncestorContainer) || !range.intersectsNode(link);
}

function isTargetInRegisteredHost(at: Element | null, container: Element): boolean {
  if (!at) return true;
  if (container.contains(at) || at.contains(container)) return true;
  const host = container.closest(".whole, .card");
  return !!host && host.contains(at);
}

function resolveSelectionTarget(at: Element | null, range: Range, rawText: string): SelectionTarget | null {
  if (at?.closest(EDITABLE) || shouldDeferLinkToDefaultMenu(at, range)) return null;
  const matched = registeredSelectionMatch(range, rawText);
  if (matched && isTargetInRegisteredHost(at, matched.container)) {
    return { is: "registered", hit: matched.hit };
  }
  if (at?.closest("img")) return null;
  const message = messageAt(at);
  if (!message) return null;
  const selected = selectionInRange(message, range, rawText);
  if (!selected) return null;
  return { is: "message", message, selected };
}

function selectionInRange(message: MessageView, range: Range, rawText: string): string {
  if (range.collapsed) return "";
  if (!message.el.contains(range.commonAncestorContainer)) return "";
  return rawText.trim();
}

function restoreSelection(range: Range) {
  const selection = getSelection();
  if (!selection) return;
  try {
    selection.removeAllRanges();
    selection.addRange(range);
  } catch {
    return;
  }
}
