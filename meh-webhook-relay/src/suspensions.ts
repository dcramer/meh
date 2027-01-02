import type { MessageBus } from "./message_bus.ts";
import type { Moderation } from "./wire.ts";

const nameOf = (kind: "account" | "github", id: string | number): string => `suspended:${kind}:${id}`;

interface Suspended {
  account?: string;
  githubId?: number;
}

export class Suspensions {
  readonly #bus: MessageBus;

  constructor(bus: MessageBus) {
    this.#bus = bus;
  }

  topicsOf({ account, githubId }: Moderation): string[] {
    return [...(account ? [nameOf("account", account)] : []), ...(githubId ? [nameOf("github", githubId)] : [])];
  }

  async has(who: Moderation): Promise<boolean> {
    return (await this.#bus.findSuspensions(this.topicsOf(who))).some((found) => found !== undefined);
  }

  async add(who: Moderation): Promise<void> {
    const suspended = await this.#withKnown(who);
    for (const name of this.topicsOf(suspended)) await this.#bus.saveSuspension(name, JSON.stringify(suspended));
    for (const topic of this.topicsOf(suspended)) await this.#bus.publish(topic, "suspended");
  }

  async remove(who: Moderation): Promise<void> {
    await this.#bus.deleteSuspensions(this.topicsOf(await this.#withKnown(who)));
  }

  async #withKnown(who: Moderation): Promise<Suspended> {
    const found = await this.#bus.findSuspensions(this.topicsOf(who));
    const known = found.flatMap((text) => (text === undefined ? [] : [JSON.parse(text) as Suspended]));
    return Object.assign({}, ...known, who) as Suspended;
  }
}
