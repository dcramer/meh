import type { RunInBackground } from "./background.ts";
import { randomId } from "./crypto.ts";
import { logFailure } from "./log.ts";
import type { MessageBus } from "./message_bus.ts";
import { type Answer, type Delivery, lineOf } from "./wire.ts";

export const ANSWER_WITHIN_MS = 4000;
const ANSWER_EXPIRES_IN_SECONDS = ANSWER_WITHIN_MS / 1000;

export const topicOf = (address: string): string => `address:${address}`;
const answerTopicOf = (deliveryId: string): string => `answer:${deliveryId}`;

export class Deliveries {
  readonly #bus: MessageBus;
  readonly #runInBackground: RunInBackground;

  constructor(bus: MessageBus, runInBackground: RunInBackground) {
    this.#bus = bus;
    this.#runInBackground = runInBackground;
  }

  isConnected(address: string): Promise<boolean> {
    return this.#bus.hasSubscribers(topicOf(address));
  }

  async send(webhook: Omit<Delivery, "id">): Promise<Answer | "disconnected" | "unanswered"> {
    const id = randomId();
    const { promise: answered, resolve } = Promise.withResolvers<Answer | "unanswered">();
    const answerByMs = Date.now() + ANSWER_WITHIN_MS;
    const timer = setTimeout(() => resolve("unanswered"), ANSWER_WITHIN_MS);
    const subscribing = this.#bus.subscribe([answerTopicOf(id)], (text) => resolve(JSON.parse(text) as Answer));
    const publish = async (): Promise<Answer | "disconnected" | "unanswered"> => {
      await subscribing;
      const leftMs = answerByMs - Date.now();
      if (leftMs <= 0) return "unanswered";
      const receivers = await this.#bus.publish(topicOf(webhook.address), lineOf({ type: "delivery", id, ...webhook }), leftMs / 1000);
      return receivers ? answered : "disconnected";
    };
    try {
      return await Promise.race([answered, publish()]);
    } finally {
      clearTimeout(timer);
      const unsubscribed = subscribing.then((its) => its.unsubscribe());
      this.#runInBackground(unsubscribed.catch((error) => logFailure("unsubscribe_failed", error)));
    }
  }

  async answer(deliveryId: string, answer: Answer): Promise<boolean> {
    return (await this.#bus.publish(answerTopicOf(deliveryId), JSON.stringify(answer), ANSWER_EXPIRES_IN_SECONDS)) > 0;
  }
}
