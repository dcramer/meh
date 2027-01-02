import type { Publisher } from "./access_token.ts";
import type { RunInBackground } from "./background.ts";
import { ConnectionStream } from "./connection_stream.ts";
import { addressOf, randomId } from "./crypto.ts";
import { ANSWER_WITHIN_MS, topicOf } from "./deliveries.ts";
import { logFailure, ReportableError } from "./log.ts";
import type { MessageBus, Subscription } from "./message_bus.ts";
import type { Suspensions } from "./suspensions.ts";
import { lineOf } from "./wire.ts";

export const CONNECTION_MS = 780_000;
export const RECONNECT_EARLY_MS = 30_000;
export const PING_INTERVAL_MS = 20_000;
export const CHECK_INTERVAL_MS = 60_000;
export const MOST_CONNECTIONS = 6;
const LEASE_SECONDS = 180;

const connectionTopicOf = (leaseId: string): string => `connection:${leaseId}`;
const newLeaseId = (): string => `${String(Date.now()).padStart(15, "0")}-${randomId()}`;

export interface ConnectRequest {
  account: Publisher;
  keys: readonly string[];
  tokenExpiresAtMs: number;
  signal: AbortSignal;
}

export class Connections {
  readonly #bus: MessageBus;
  readonly #suspensions: Suspensions;
  readonly #publicUrl: string;
  readonly #runInBackground: RunInBackground;

  constructor(bus: MessageBus, suspensions: Suspensions, publicUrl: string, runInBackground: RunInBackground) {
    this.#bus = bus;
    this.#suspensions = suspensions;
    this.#publicUrl = publicUrl;
    this.#runInBackground = runInBackground;
  }

  async open({ account, keys, tokenExpiresAtMs, signal }: ConnectRequest): Promise<ReadableStream<Uint8Array> | "suspended"> {
    const holder = `connections:${account.account}`;
    const leaseId = newLeaseId();
    const addresses = keys.map(addressOf);
    const subscriptions: Subscription[] = [];
    let wasInterrupted = false;
    const stream = new ConnectionStream(async () => {
      stopWatching();
      const released = await Promise.allSettled([...subscriptions.map((its) => its.unsubscribe()), this.#bus.releaseLease(holder, leaseId)]);
      for (const its of released) if (its.status === "rejected") logFailure("disconnect_failed", its.reason);
    });
    const stopWatching = this.#bus.onInterrupted(() => {
      wasInterrupted = true;
      stream.cut();
    });
    this.#runInBackground(stream.ended);
    let wasReplaced = false;
    const isReplaced = (): void => {
      wasReplaced = true;
      if (!stream.isStarted) return;
      stream.write(lineOf({ type: "replaced" }));
      void stream.end();
    };
    let leases: string[];
    try {
      subscriptions.push(await this.#bus.subscribe(this.#suspensions.topicsOf(account), () => stream.cut()));
      subscriptions.push(await this.#bus.subscribe(addresses.map(topicOf), (line) => stream.writeIfItFits(line)));
      subscriptions.push(await this.#bus.subscribe([connectionTopicOf(leaseId)], isReplaced));
      leases = await this.#bus.acquireLease(holder, leaseId, LEASE_SECONDS);
      const isSuspended = await this.#suspensions.has(account);
      if (wasInterrupted) throw new ReportableError("The message bus was interrupted while a gateway connected");
      if (isSuspended || stream.isCut) {
        await stream.end();
        return "suspended";
      }
    } catch (error) {
      await stream.end();
      throw error;
    }

    const lastsMs = Math.min(CONNECTION_MS, tokenExpiresAtMs - Date.now());
    stream.start(lineOf({ type: "ready", urls: addresses.map((address) => `${this.#publicUrl}/v1/hooks/${address}`), answer_within_ms: ANSWER_WITHIN_MS }));
    if (wasReplaced) isReplaced();
    stream.every(PING_INTERVAL_MS, () => stream.write(lineOf({ type: "ping" })));
    stream.every(CHECK_INTERVAL_MS, () => void this.#check(stream, account, holder, leaseId, isReplaced));
    stream.after(lastsMs - RECONNECT_EARLY_MS, () => stream.write(lineOf({ type: "reconnect" })));
    stream.after(lastsMs, () => void stream.end());
    signal.addEventListener("abort", () => stream.cut(), { once: true });
    if (signal.aborted) stream.cut();
    else this.#runInBackground(this.#replaceOldest(holder, leases));
    return stream.readable;
  }

  async #check(stream: ConnectionStream, account: Publisher, holder: string, leaseId: string, isReplaced: () => void): Promise<void> {
    stream.cutIfNothingWasRead();
    try {
      if (await this.#suspensions.has(account)) stream.cut();
      if (!stream.isCut && !(await this.#bus.renewLease(holder, leaseId, LEASE_SECONDS, MOST_CONNECTIONS))) isReplaced();
    } catch (error) {
      logFailure("connection_check_failed", error);
      stream.cut();
    }
  }

  async #replaceOldest(holder: string, leases: readonly string[]): Promise<void> {
    const oldest = leases.toSorted().slice(0, Math.max(0, leases.length - MOST_CONNECTIONS));
    try {
      for (const leaseId of oldest) {
        const isThere = (await this.#bus.publish(connectionTopicOf(leaseId), "replaced")) > 0;
        if (!isThere) await this.#bus.releaseLease(holder, leaseId);
      }
    } catch (error) {
      logFailure("replace_failed", error);
    }
  }
}
