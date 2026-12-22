import { el } from "./dom.ts";
import type { Event } from "./proto.ts";
import { spent } from "./time.ts";
import type { Turns } from "./turns.ts";

export class Aloud {
  readonly el = el("div", { class: "aloud" });

  constructor() {
    this.el.setAttribute("role", "status");
  }

  hear(event: Event, turns: Turns, agent: string) {
    const said = words(event, turns, agent);
    if (said) this.el.textContent = said;
  }
}

function words(event: Event, turns: Turns, agent: string): string {
  if (event.kind === "asked") return `${agent} needs you. ${event.question}`;
  if (event.kind === "secret_asked") return `${agent} needs ${event.name}. ${event.why}`;
  if (event.kind !== "turn_finished") return "";
  if (event.outcome === "failed") return `The turn failed. ${event.error ?? ""}`;
  const turn = turns.last;
  if (turn?.state !== "done" || turn.quiet) return "";
  return event.outcome === "finished" ? `${agent} finished after ${spent(turn.workedMs)}.` : `${agent} stopped.`;
}
