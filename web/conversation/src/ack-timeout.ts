import type { Id, Sending } from "./proto.ts";

const SILENT_AFTER_MS = 5000;

export class Silence {
  #since = new Map<Id, { name: string; at: number }>();
  #messages: readonly Sending[] = [];
  #next: ReturnType<typeof setTimeout> | undefined;
  #changed: () => void;

  constructor(changed: () => void) {
    this.#changed = changed;
  }

  hear(messages: readonly Sending[]) {
    const before = this.#since;
    this.#messages = messages;
    this.#since = new Map(messages.flatMap(({ id, handed_to: name, content }) => {
      const isQuick = content.every(({ type }) => type === "text");
      if (!name || !isQuick) return [];
      const known = before.get(id);
      return [[id, known?.name === name ? known : { name, at: Date.now() }]];
    }));
    this.#waits();
  }

  keepsBack({ id, from, not_sent }: Sending): string | null {
    if (from || not_sent !== null) return null;
    const at = this.#messages.findIndex((message) => message.id === id);
    const first = this.#messages.slice(0, at + 1).map((message) => this.#since.get(message.id)).find((its) => its && isSilent(its));
    return first?.name ?? null;
  }

  #waits() {
    clearTimeout(this.#next);
    const left = [...this.#since.values()].filter((its) => !isSilent(its)).map(({ at }) => at + SILENT_AFTER_MS - Date.now());
    if (!left.length) return;
    this.#next = setTimeout(() => {
      this.#changed();
      this.#waits();
    }, Math.min(...left));
  }
}

const isSilent = ({ at }: { at: number }) => Date.now() - at >= SILENT_AFTER_MS;
