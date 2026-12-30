import { isAway, onComputer } from "../remote-host.ts";
import { el, iconButton, name, setIcon } from "../dom.ts";
import type { ItemOf } from "../items.ts";
import { type Send, drawSaid } from "../markdown-view.ts";
import type { Id } from "../proto.ts";
import { lasts } from "../time.ts";

export class SecretCard {
  readonly el: HTMLElement;
  readonly id: Id;
  readonly #name: string;
  readonly #minutes: number;
  #send: Send;
  #agent = "";
  #headline = el("p", { class: "headline" });
  #field = el("div", { class: "field" });
  #typed = document.createElement("input");
  #count = el("span", { class: "line-count" });
  #preview = document.createElement("textarea");
  #lines: string | null = null;
  #eye: HTMLButtonElement;
  #note = el("span", { class: "note" });
  #notNow = el("button", { class: "button", onclick: () => this.#tell(null) }, "Not now");
  #give = el("button", { class: "button main", onclick: () => this.#giveIt() }, el("span", {}, "Give it"), el("span", { class: "ring" }));
  #isGoing = false;
  #trouble = "";

  constructor(asked: ItemOf<"secret">, agent: string, send: Send) {
    this.id = asked.id;
    this.#name = asked.name;
    this.#minutes = asked.minutes;
    this.#send = send;
    this.#eye = iconButton("shown", "Show", () => this.#show(this.#typed.type === "password"));
    this.#typed.type = "password";
    this.#typed.placeholder = "Paste it here";
    this.#preview.wrap = "off";
    this.#preview.hidden = true;
    const fields: HTMLElement[] = [this.#typed, this.#preview];
    for (const field of fields) {
      Object.assign(field, { autocomplete: "off", spellcheck: false, autocapitalize: "off" });
      field.setAttribute("aria-label", asked.name);
      field.setAttribute("autocorrect", "off");
      field.addEventListener("paste", (event) => this.#paste(event));
      field.addEventListener("keydown", (event) => {
        if (event.key === "Enter" && !event.isComposing) {
          event.preventDefault();
          this.#giveIt();
        }
      });
    }
    this.#typed.addEventListener("input", () => this.#changed(null));
    this.#typed.addEventListener("beforeinput", () => this.#startOver());
    this.#preview.addEventListener("beforeinput", () => this.#preview.select());
    this.#preview.addEventListener("input", () => this.#replace(this.#preview.value));
    this.#field.append(this.#typed, this.#count, this.#preview, this.#eye);
    this.el = el(
      "div",
      { class: "question secret" },
      el("div", { class: "asks" }, el("span", { class: "needs-you" }), el("div", {}, this.#headline, el("p", { class: "why" }, ...drawSaid(asked.why, send)))),
      this.#field,
      el("div", { class: "foot" }, this.#note, this.#notNow, this.#give),
    );
    this.el.setAttribute("role", "group");
    this.#count.setAttribute("role", "status");
    this.#note.setAttribute("role", "status");
    this.rename(agent);
    this.draw();
  }

  rename(agent: string) {
    if (agent === this.#agent) return;
    this.#agent = agent;
    this.el.setAttribute("aria-label", `${agent} needs you`);
    this.#headline.replaceChildren(`${agent} needs `, el("code", {}, this.#name));
  }

  told(error: string | null) {
    if (error === null) return;
    this.#isGoing = false;
    this.#trouble = `That didn't work: ${error}.`;
    this.draw();
  }

  draw() {
    const isOffline = isAway();
    const isLocked = this.#isGoing || isOffline;
    this.#typed.disabled = this.#notNow.disabled = isLocked;
    this.#give.disabled = isLocked || !this.#value;
    this.#give.classList.toggle("is-sent", this.#isGoing);
    this.#give.setAttribute("aria-busy", String(this.#isGoing));
    this.#eye.classList.toggle("unused", isLocked || !this.#typed.value);
    if (isLocked) {
      if (!this.#preview.hidden) this.#field.style.minHeight = `${this.#field.offsetHeight}px`;
      this.#show(false);
    }
    const says = isOffline ? `${onComputer().slice(3)} is offline.` : this.#trouble || `Kept ${onComputer()} for ${lasts(this.#minutes)}, for this thread only.`;
    this.#note.textContent = this.#note.title = says;
  }

  get #value(): string {
    return (this.#lines ?? this.#typed.value).trim();
  }

  #paste(event: ClipboardEvent) {
    const text = event.clipboardData?.getData("text/plain") ?? "";
    if (this.#lines === null && !/[\r\n]/.test(text.trim())) return;
    event.preventDefault();
    this.#replace(text);
  }

  #replace(text: string) {
    const multiline = /[\r\n]/.test(text.trim());
    this.#typed.value = multiline ? "••••••••" : text;
    this.#changed(multiline ? text : null);
  }

  #startOver() {
    if (this.#lines === null) return;
    this.#typed.value = "";
    this.#changed(null);
  }

  #changed(lines: string | null) {
    if (lines !== null || this.#lines !== null) {
      this.#field.style.minHeight = "";
      this.#lines = lines;
      const count = lines?.trim().split(/\r\n?|\n/).length ?? 0;
      this.#count.textContent = count ? `${count} lines` : "";
      this.#show(this.#typed.type === "text");
    }
    this.#trouble = "";
    this.draw();
  }

  #show(on: boolean) {
    const focused = document.activeElement === this.#typed || document.activeElement === this.#preview;
    this.#typed.type = on ? "text" : "password";
    const preview = on && this.#lines !== null;
    this.#typed.hidden = this.#count.hidden = preview;
    this.#preview.hidden = !preview;
    this.#preview.value = preview ? this.#value : "";
    if (preview) {
      this.#field.style.minHeight = "";
      const rows = Math.min(6, this.#preview.value.split("\n").length);
      this.#preview.rows = rows;
      if (this.#preview.scrollWidth > this.#preview.clientWidth) this.#preview.rows++;
    }
    if (focused) (preview ? this.#preview : this.#typed).focus();
    setIcon(this.#eye, on ? "hidden" : "shown");
    name(this.#eye, on ? "Hide" : "Show");
  }

  #giveIt() {
    if (!this.#give.disabled) this.#tell(this.#value);
  }

  #tell(value: string | null) {
    this.#isGoing = true;
    this.#trouble = "";
    this.draw();
    this.#send({ call: "giveSecret", request: this.id, value });
  }
}
