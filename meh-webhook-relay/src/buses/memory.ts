import type { MessageBus, MessageListener, Subscription } from "../message_bus.ts";

interface Counter {
  count: number;
  endsAtMs: number;
}

export class MemoryMessageBus implements MessageBus {
  readonly #listeners = new Map<string, Set<MessageListener>>();
  readonly #counters = new Map<string, Counter>();
  readonly #leases = new Map<string, Map<string, number>>();
  readonly #suspensions = new Map<string, string>();

  onInterrupted(): () => void {
    return () => {};
  }

  async subscribe(topics: readonly string[], listener: MessageListener): Promise<Subscription> {
    const own: MessageListener = (message) => listener(message);
    for (const topic of topics) {
      const listeners = this.#listeners.get(topic) ?? new Set();
      this.#listeners.set(topic, listeners.add(own));
    }
    return {
      unsubscribe: async () => {
        for (const topic of topics) {
          const listeners = this.#listeners.get(topic);
          listeners?.delete(own);
          if (listeners?.size === 0) this.#listeners.delete(topic);
        }
      },
    };
  }

  async publish(topic: string, message: string): Promise<number> {
    const listeners = [...(this.#listeners.get(topic) ?? [])];
    for (const listener of listeners) listener(message);
    return listeners.length;
  }

  async hasSubscribers(topic: string): Promise<boolean> {
    return this.#listeners.has(topic);
  }

  async increment(name: string, windowSeconds: number): Promise<number> {
    const now = Date.now();
    for (const [other, { endsAtMs }] of this.#counters) if (endsAtMs <= now) this.#counters.delete(other);
    const counter = this.#counters.get(name) ?? { count: 0, endsAtMs: now + windowSeconds * 1000 };
    counter.count += 1;
    this.#counters.set(name, counter);
    return counter.count;
  }

  async acquireLease(holder: string, leaseId: string, seconds: number): Promise<string[]> {
    const now = Date.now();
    const leases = this.#leases.get(holder) ?? new Map<string, number>();
    for (const [other, endsAtMs] of leases) if (endsAtMs <= now) leases.delete(other);
    this.#leases.set(holder, leases.set(leaseId, now + seconds * 1000));
    return [...leases.keys()];
  }

  async renewLease(holder: string, leaseId: string, seconds: number, mostLeases: number): Promise<boolean> {
    const now = Date.now();
    const leases = this.#leases.get(holder) ?? new Map<string, number>();
    const newer = [...leases].filter(([other, endsAtMs]) => other > leaseId && endsAtMs > now);
    if (newer.length >= mostLeases) return false;
    this.#leases.set(holder, leases.set(leaseId, now + seconds * 1000));
    return true;
  }

  async releaseLease(holder: string, leaseId: string): Promise<void> {
    const leases = this.#leases.get(holder);
    leases?.delete(leaseId);
    if (leases?.size === 0) this.#leases.delete(holder);
  }

  async findSuspensions(names: readonly string[]): Promise<(string | undefined)[]> {
    return names.map((name) => this.#suspensions.get(name));
  }

  async saveSuspension(name: string, suspension: string): Promise<void> {
    this.#suspensions.set(name, suspension);
  }

  async deleteSuspensions(names: readonly string[]): Promise<void> {
    for (const name of names) this.#suspensions.delete(name);
  }

  async ping(): Promise<void> {}

  async cleanUp(): Promise<void> {}

  async close(): Promise<void> {
    this.#listeners.clear();
  }
}
