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
  #typed = document.createElement("input");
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
    Object.assign(this.#typed, { type: "password", autocomplete: "off", spellcheck: false, autocapitalize: "off", placeholder: "Paste it here" });
    this.#typed.setAttribute("aria-label", asked.name);
    this.#typed.setAttribute("autocorrect", "off");
    this.#typed.addEventListener("input", () => this.#changed(null));
    this.#typed.addEventListener("beforeinput", () => this.#startOver());
    this.#typed.addEventListener("paste", (event) => this.#paste(event));
    this.#typed.addEventListener("keydown", (event) => {
      if (event.key === "Enter" && !event.isComposing) this.#giveIt();
    });
    this.el = el(
      "div",
      { class: "question secret" },
      el("div", { class: "asks" }, el("span", { class: "needs-you" }), el("div", {}, this.#headline, el("p", { class: "why" }, ...drawSaid(asked.why, send)))),
      el("div", { class: "field" }, this.#typed, this.#eye),
      el("div", { class: "foot" }, this.#note, this.#notNow, this.#give),
    );
    this.el.setAttribute("role", "group");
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
    if (isLocked) this.#show(false);
    const says = isOffline ? `${onComputer().slice(3)} is offline.` : this.#trouble || `Kept ${onComputer()} for ${lasts(this.#minutes)}, for this thread only.`;
    this.#note.textContent = this.#note.title = says;
  }

  get #value(): string {
    return (this.#lines ?? this.#typed.value).trim();
  }

  #paste(event: ClipboardEvent) {
    const text = event.clipboardData?.getData("text/plain") ?? "";
    if (!/[\r\n]/.test(text.trim())) return;
    event.preventDefault();
    this.#typed.value = text.trim().replace(/\s+/g, " ");
    this.#changed(text);
  }

  #startOver() {
    if (this.#lines === null) return;
    this.#typed.value = "";
    this.#changed(null);
  }

  #changed(lines: string | null) {
    this.#lines = lines;
    this.#trouble = "";
    this.draw();
  }

  #show(on: boolean) {
    this.#typed.type = on ? "text" : "password";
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
